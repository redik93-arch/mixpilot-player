/* Прослойка между FFmpeg и Rust. Что делает каждая функция, написано в sound.h.
 *
 * Звук отдаётся таким, каким его удобно монтировать: частота и числа — как в файле, а меняется только
 * то, с чем лента не справится. Многоканальный звук (5.1 из фильма) сводится в стерео, частоты выше
 * 192 кГц (DSD) — в 88,2 или 96 кГц. */

#include "sound.h"

#include <string.h>

#include "libavcodec/avcodec.h"
#include "libavformat/avformat.h"
#include "libavutil/avstring.h"
#include "libavutil/channel_layout.h"
#include "libavutil/intreadwrite.h"
#include "libavutil/log.h"
#include "libavutil/mathematics.h"
#include "libavutil/mem.h"
#include "libavutil/samplefmt.h"
#include "libswresample/swresample.h"

/* По столько байтов читается файл. */
#define IO_BUFFER (256 * 1024)
/* Выше этой частоты звук пересчитывается вниз: лента и звуковые карты таких частот не знают. */
#define RATE_MOST 192000
/* Тишина на месте одного испорченного куска — не длиннее стольких секунд: длина куска взята из файла, а
 * он испорчен. */
#define SILENCE_MOST 1
/* Тишина на месте всего, что пропало подряд, тоже не бесконечна: время целого куска бывает неверным. */
#define GAP_MOST 600

struct MpSound {
    void *file;
    MpRead read;
    MpSeek seek;
    MpSize size;
    /* Место в файле, с которого прочитается следующий байт. */
    int64_t at;
    /* Программа не смогла прочитать файл. */
    int read_failed;

    AVIOContext *io;
    AVFormatContext *format;
    AVCodecContext *codec;
    AVPacket *packet;
    AVFrame *frame;
    int stream;
    /* Кадр уже распакован и ждёт следующего вызова: по первому кадру узнаётся, какой в файле звук. */
    int ready;
    /* Файл прочитан до конца: распаковщик отдаёт последнее. */
    int draining;
    /* Длина куска, который распаковщик получил последним, в единицах времени дорожки. */
    int64_t duration;

    /* Каким звук отдаётся. */
    int out_rate;
    AVChannelLayout out_layout;
    enum AVSampleFormat out_format;
    /* Каким он пришёл из распаковщика в прошлый раз: посреди файла это иногда меняется. */
    int in_rate;
    AVChannelLayout in_layout;
    enum AVSampleFormat in_format;
    SwrContext *convert;

    uint8_t *data;
    unsigned data_size;
    /* После последнего целого кадра что-то пропало, и вот сколько тишины встанет на это место. */
    int broken;
    int64_t silence;
    int64_t damaged;
    /* Время последнего кадра, у которого оно было, и сколько кадров звука вышло с тех пор. */
    int64_t time;
    int64_t since;
    /* Первый кусок звука: где он лежит в файле и сколько длится. */
    int64_t first_at;
    int64_t first_duration;
};

static int read_file(void *opaque, uint8_t *buffer, int size)
{
    MpSound *sound = opaque;
    int got = sound->read(sound->file, buffer, size);
    if (got < 0) {
        sound->read_failed = 1;
        return AVERROR(EIO);
    }
    sound->at += got;
    return got ? got : AVERROR_EOF;
}

static int64_t seek_file(void *opaque, int64_t offset, int whence)
{
    MpSound *sound = opaque;
    int64_t size;
    if (whence & AVSEEK_SIZE) {
        size = sound->size(sound->file);
        return size < 0 ? AVERROR(ENOSYS) : size;
    }
    whence &= ~AVSEEK_FORCE;
    if (whence == SEEK_CUR) {
        offset += sound->at;
    } else if (whence == SEEK_END) {
        size = sound->size(sound->file);
        if (size < 0)
            return AVERROR(ENOSYS);
        offset += size;
    } else if (whence != SEEK_SET) {
        return AVERROR(EINVAL);
    }
    if (offset < 0)
        return AVERROR(EINVAL);
    offset = sound->seek(sound->file, offset);
    if (offset < 0) {
        sound->read_failed = 1;
        return AVERROR(EIO);
    }
    sound->at = offset;
    return offset;
}

/* Запись может ссылаться на другие файлы и адреса: их не открываем. */
static int refuse_others(AVFormatContext *format, AVIOContext **io, const char *url, int flags,
                         AVDictionary **options)
{
    (void)format, (void)url, (void)flags, (void)options;
    *io = NULL;
    return AVERROR(EPERM);
}

static int failure(const MpSound *sound, int error, int otherwise)
{
    if (error == AVERROR(ENOMEM))
        return MP_NO_MEMORY;
    return sound->read_failed ? MP_READ_FAILED : otherwise;
}

/* Покупка с защитой от копирования в файле MP4. */
static int is_protected(const AVCodecParameters *parameters)
{
    return parameters->codec_tag == MKTAG('d', 'r', 'm', 's') ||
           parameters->codec_tag == MKTAG('e', 'n', 'c', 'a') ||
           parameters->codec_tag == MKTAG('a', 'a', 'v', 'd');
}

static int is_lossless(enum AVCodecID codec)
{
    const AVCodecDescriptor *about = avcodec_descriptor_get(codec);
    return about && (about->props & AV_CODEC_PROP_LOSSLESS) && !(about->props & AV_CODEC_PROP_LOSSY);
}

/* Найти в файле звук и подготовить его распаковщик. */
static int find_sound(MpSound *sound, MpInfo *info)
{
    AVFormatContext *format = sound->format;
    const AVCodec *decoder = NULL;
    const AVCodecParameters *parameters;
    unsigned k;
    int error, found;

    sound->stream = av_find_best_stream(format, AVMEDIA_TYPE_AUDIO, -1, -1, &decoder, 0);
    found = sound->stream >= 0;
    /* распаковать нечего или нечем: называем первую звуковую дорожку файла */
    for (k = 0; k < format->nb_streams && sound->stream < 0; k++)
        if (format->streams[k]->codecpar->codec_type == AVMEDIA_TYPE_AUDIO)
            sound->stream = (int)k;
    if (sound->stream < 0)
        return failure(sound, 0, MP_NO_SOUND);
    parameters = format->streams[sound->stream]->codecpar;
    av_strlcpy(info->container, format->iformat->name, sizeof(info->container));
    if (parameters->codec_id != AV_CODEC_ID_NONE)
        av_strlcpy(info->codec, avcodec_get_name(parameters->codec_id), sizeof(info->codec));
    if (is_protected(parameters))
        return MP_PROTECTED;
    if (!found)
        return failure(sound, 0, avcodec_find_decoder(parameters->codec_id) ? MP_DAMAGED : MP_NO_DECODER);
    /* картинки, субтитры и прочие дорожки файла не читаются */
    for (k = 0; k < format->nb_streams; k++)
        format->streams[k]->discard = (int)k == sound->stream ? AVDISCARD_DEFAULT : AVDISCARD_ALL;

    sound->codec = avcodec_alloc_context3(decoder);
    if (!sound->codec)
        return MP_NO_MEMORY;
    error = avcodec_parameters_to_context(sound->codec, parameters);
    if (error < 0)
        return failure(sound, error, MP_DAMAGED);
    sound->codec->pkt_timebase = format->streams[sound->stream]->time_base;
    sound->codec->thread_count = 1;
    /* у звука без потерь есть контрольная сумма: не сошлась — вместо него был бы громкий шум */
    if (is_lossless(parameters->codec_id))
        sound->codec->err_recognition |= AV_EF_CRCCHECK | AV_EF_EXPLODE;
    error = avcodec_open2(sound->codec, decoder, NULL);
    return error < 0 ? failure(sound, error, MP_DAMAGED) : MP_OK;
}

/* Последний кусок не распаковался: на его месте будет тишина той же длины, чтобы всё после него осталось
 * там, где было. */
static void lost(MpSound *sound)
{
    AVRational base = sound->format->streams[sound->stream]->time_base;
    int64_t frames = 0;

    /* до первого целого куска молчать не о чем */
    if (!sound->out_rate)
        return;
    sound->broken = 1;
    if (sound->duration > 0)
        frames = av_rescale_q(sound->duration, base, (AVRational){1, sound->out_rate});
    else if (sound->codec->frame_size > 0)
        frames = av_rescale(sound->codec->frame_size, sound->out_rate, sound->in_rate);
    sound->silence += FFMIN(frames, (int64_t)sound->out_rate * SILENCE_MOST);
    sound->duration = 0;
}

/* Короткий ogg весь лежит на одной странице. Его первый кусок только разгоняет распаковщик, а FFmpeg
 * считает его звуком и срезает с конца лишнее: петля вышла бы короче на три миллисекунды. */
static void mend_short_ogg(MpSound *sound)
{
    AVPacket *packet = sound->packet;
    uint8_t *skip;
    size_t size;

    if (sound->codec->codec_id != AV_CODEC_ID_VORBIS || strcmp(sound->format->iformat->name, "ogg"))
        return;
    if (sound->first_at < 0) {
        sound->first_at = packet->pos;
        sound->first_duration = packet->duration;
    }
    skip = av_packet_get_side_data(packet, AV_PKT_DATA_SKIP_SAMPLES, &size);
    if (skip && size >= 8 && packet->pos == sound->first_at)
        AV_WL32(skip + 4, (uint32_t)FFMAX(0, (int64_t)AV_RL32(skip + 4) - sound->first_duration));
}

/* Дать распаковщику следующий кусок файла, а в конце файла — сказать ему, что кусков больше нет. */
static int feed(MpSound *sound)
{
    int error;

    for (;;) {
        error = av_read_frame(sound->format, sound->packet);
        if (error == AVERROR(ENOMEM))
            return MP_NO_MEMORY;
        if (error < 0) {
            if (sound->read_failed)
                return MP_READ_FAILED;
            sound->draining = 1;
            avcodec_send_packet(sound->codec, NULL);
            return MP_OK;
        }
        if (sound->packet->stream_index != sound->stream) {
            av_packet_unref(sound->packet);
            continue;
        }
        sound->duration = sound->packet->duration;
        mend_short_ogg(sound);
        error = avcodec_send_packet(sound->codec, sound->packet);
        av_packet_unref(sound->packet);
        if (error >= 0)
            return MP_OK;
        if (error == AVERROR(ENOMEM))
            return MP_NO_MEMORY;
        lost(sound);
    }
}

/* Распаковать следующий кадр в `sound->frame`. 1 — есть, 0 — звук кончился, меньше нуля — ошибка. */
static int next_frame(MpSound *sound)
{
    int error;

    for (;;) {
        error = avcodec_receive_frame(sound->codec, sound->frame);
        if (error >= 0) {
            if (sound->frame->nb_samples > 0 && sound->frame->sample_rate > 0 &&
                sound->frame->ch_layout.nb_channels > 0)
                return 1;
            av_frame_unref(sound->frame);
            continue;
        }
        if (error == AVERROR(ENOMEM))
            return -MP_NO_MEMORY;
        if (sound->draining)
            return 0;
        if (error != AVERROR(EAGAIN))
            lost(sound);
        error = feed(sound);
        if (error != MP_OK)
            return -error;
    }
}

/* Пришёл целый кадр. Если перед ним что-то пропало, его время точнее скажет, сколько: иногда вместе с
 * испорченным куском из файла выпадают и соседние, а их длины никто не назвал. */
static void arrived(MpSound *sound)
{
    const AVFrame *frame = sound->frame;
    AVRational base = sound->format->streams[sound->stream]->time_base;
    AVRational frames = {1, sound->out_rate};
    /* время в некоторых файлах округлено до миллисекунды: ближе этого длина кусков вернее */
    int64_t near = sound->out_rate / 500;

    if (sound->broken && frame->pts != AV_NOPTS_VALUE && sound->time != AV_NOPTS_VALUE) {
        int64_t gap = av_rescale_q(frame->pts - sound->time, base, frames) - sound->since;
        if (gap >= 0 && gap <= (int64_t)sound->out_rate * GAP_MOST && FFABS(gap - sound->silence) > near)
            sound->silence = gap;
    }
    sound->broken = 0;
    if (frame->pts != AV_NOPTS_VALUE) {
        sound->time = frame->pts;
        sound->since = 0;
    }
    sound->since += av_rescale(frame->nb_samples, sound->out_rate, frame->sample_rate);
}

/* Настроить пересчёт под звук, который пришёл из распаковщика. */
static int follow(MpSound *sound)
{
    const AVFrame *frame = sound->frame;
    int error;

    if (sound->convert && sound->in_rate == frame->sample_rate && sound->in_format == frame->format &&
        !av_channel_layout_compare(&sound->in_layout, &frame->ch_layout))
        return MP_OK;
    swr_free(&sound->convert);
    error = swr_alloc_set_opts2(&sound->convert, &sound->out_layout, sound->out_format, sound->out_rate,
                                &frame->ch_layout, frame->format, frame->sample_rate, 0, NULL);
    if (error >= 0)
        error = swr_init(sound->convert);
    if (error < 0) {
        swr_free(&sound->convert);
        return error == AVERROR(ENOMEM) ? MP_NO_MEMORY : MP_DAMAGED;
    }
    sound->in_rate = frame->sample_rate;
    sound->in_format = frame->format;
    av_channel_layout_uninit(&sound->in_layout);
    return av_channel_layout_copy(&sound->in_layout, &frame->ch_layout) < 0 ? MP_NO_MEMORY : MP_OK;
}

/* По первому кадру решить, каким отдавать звук. */
static int choose(MpSound *sound)
{
    const AVFrame *frame = sound->frame;
    enum AVSampleFormat packed = av_get_packed_sample_fmt(frame->format);
    int bits = sound->codec->bits_per_raw_sample;
    int channels = frame->ch_layout.nb_channels;
    int known = frame->ch_layout.order != AV_CHANNEL_ORDER_UNSPEC;
    int result;

    /* целые числа отдаются теми же числами: звук без потерь остаётся точным до последнего бита */
    if (packed == AV_SAMPLE_FMT_U8 || packed == AV_SAMPLE_FMT_S16)
        sound->out_format = AV_SAMPLE_FMT_S16;
    else if (packed == AV_SAMPLE_FMT_S32 && bits > 0 && bits <= 24)
        sound->out_format = AV_SAMPLE_FMT_S32;
    else
        sound->out_format = AV_SAMPLE_FMT_FLT;

    sound->out_rate = frame->sample_rate;
    if (sound->out_rate > RATE_MOST) {
        while (sound->out_rate > RATE_MOST / 2)
            sound->out_rate /= 2;
        sound->out_format = AV_SAMPLE_FMT_FLT;
    }

    if (channels > 2 && known) {
        AVChannelLayout stereo = AV_CHANNEL_LAYOUT_STEREO;
        enum AVSampleFormat exact = sound->out_format;
        sound->out_layout = stereo;
        sound->out_format = AV_SAMPLE_FMT_FLT;
        result = follow(sound);
        if (result != MP_DAMAGED)
            return result;
        /* такое расположение каналов в стерео не сводится: они остаются как есть */
        sound->out_format = exact;
    }
    if (av_channel_layout_copy(&sound->out_layout, &frame->ch_layout) < 0)
        return MP_NO_MEMORY;
    return follow(sound);
}

static void describe(const MpSound *sound, MpInfo *info)
{
    const AVStream *stream = sound->format->streams[sound->stream];
    AVRational frames = {1, sound->out_rate};

    info->rate = sound->out_rate;
    info->channels = sound->out_layout.nb_channels;
    info->samples = sound->out_format == AV_SAMPLE_FMT_S16   ? MP_S16
                    : sound->out_format == AV_SAMPLE_FMT_S32 ? MP_S24
                                                             : MP_F32;
    info->file_rate = sound->frame->sample_rate;
    info->file_channels = sound->frame->ch_layout.nb_channels;
    if (stream->duration > 0)
        info->frames = av_rescale_q(stream->duration, stream->time_base, frames);
    else if (sound->format->duration > 0)
        info->frames = av_rescale_q(sound->format->duration, AV_TIME_BASE_Q, frames);
    else
        info->frames = -1;
}

static int open_sound(MpSound *sound, const char *name, MpInfo *info)
{
    uint8_t *buffer = av_malloc(IO_BUFFER);
    int result, error;

    if (!buffer)
        return MP_NO_MEMORY;
    sound->io = avio_alloc_context(buffer, IO_BUFFER, 0, sound, read_file, NULL, seek_file);
    if (!sound->io) {
        av_free(buffer);
        return MP_NO_MEMORY;
    }
    sound->format = avformat_alloc_context();
    sound->packet = av_packet_alloc();
    sound->frame = av_frame_alloc();
    if (!sound->format || !sound->packet || !sound->frame)
        return MP_NO_MEMORY;
    sound->format->pb = sound->io;
    sound->format->flags |= AVFMT_FLAG_CUSTOM_IO;
    sound->format->io_open = refuse_others;
    error = avformat_open_input(&sound->format, name, NULL, NULL);
    if (error < 0)
        return failure(sound, error, MP_NOT_SOUND);
    error = avformat_find_stream_info(sound->format, NULL);
    if (error < 0)
        return failure(sound, error, MP_NOT_SOUND);
    result = find_sound(sound, info);
    if (result != MP_OK)
        return result;
    result = next_frame(sound);
    if (result <= 0)
        return result < 0 ? -result : failure(sound, 0, MP_DAMAGED);
    result = choose(sound);
    if (result != MP_OK)
        return result;
    sound->time = AV_NOPTS_VALUE;
    arrived(sound);
    sound->ready = 1;
    describe(sound, info);
    return MP_OK;
}

int mp_sound_open(void *file, MpRead read, MpSeek seek, MpSize size, const char *name, MpSound **opened,
                  MpInfo *info)
{
    MpSound *sound = av_mallocz(sizeof(*sound));
    int result;

    memset(info, 0, sizeof(*info));
    *opened = NULL;
    if (!sound)
        return MP_NO_MEMORY;
    av_log_set_level(AV_LOG_QUIET);
    sound->file = file;
    sound->read = read;
    sound->seek = seek;
    sound->size = size;
    sound->first_at = -1;
    result = open_sound(sound, name, info);
    if (result == MP_OK)
        *opened = sound;
    else
        mp_sound_close(sound);
    return result;
}

/* Место под `frames` кадров в `sound->data`. */
static int room(MpSound *sound, int64_t frames)
{
    int64_t bytes = frames * sound->out_layout.nb_channels * av_get_bytes_per_sample(sound->out_format);
    if (bytes > INT32_MAX)
        return MP_NO_MEMORY;
    av_fast_malloc(&sound->data, &sound->data_size, (size_t)bytes + 1);
    return sound->data ? MP_OK : MP_NO_MEMORY;
}

/* Пересчитать кадр из распаковщика, а без него — забрать то, что осталось внутри пересчёта. */
static int converted(MpSound *sound, const AVFrame *frame, const uint8_t **data)
{
    int given = frame ? frame->nb_samples : 0;
    int most = swr_get_out_samples(sound->convert, given);
    int got;

    if (most <= 0)
        return 0;
    if (room(sound, most) != MP_OK)
        return -MP_NO_MEMORY;
    got = swr_convert(sound->convert, &sound->data, most,
                      frame ? (const uint8_t *const *)frame->extended_data : NULL, given);
    *data = sound->data;
    return got < 0 ? -MP_NO_MEMORY : got;
}

int mp_sound_next(MpSound *sound, const uint8_t **data)
{
    int got, result;

    *data = NULL;
    for (;;) {
        if (!sound->ready) {
            got = next_frame(sound);
            if (got < 0)
                return got;
            if (!got)
                /* звук кончился: внутри пересчёта частоты мог остаться хвост */
                return sound->convert ? converted(sound, NULL, data) : 0;
            arrived(sound);
            sound->ready = 1;
        }
        if (sound->silence > 0) {
            /* целый кусок пришёл: сначала тишина на месте тех, что пропали перед ним */
            got = (int)FFMIN(sound->silence, sound->out_rate);
            if (room(sound, got) != MP_OK)
                return -MP_NO_MEMORY;
            memset(sound->data, 0, sound->data_size);
            sound->silence -= got;
            sound->damaged += got;
            *data = sound->data;
            return got;
        }
        sound->ready = 0;
        result = follow(sound);
        if (result == MP_NO_MEMORY)
            return -result;
        got = result == MP_OK ? converted(sound, sound->frame, data) : 0;
        av_frame_unref(sound->frame);
        if (got)
            return got;
    }
}

int64_t mp_sound_damaged(const MpSound *sound)
{
    return sound->damaged;
}

void mp_sound_close(MpSound *sound)
{
    if (!sound)
        return;
    swr_free(&sound->convert);
    av_channel_layout_uninit(&sound->in_layout);
    av_channel_layout_uninit(&sound->out_layout);
    av_freep(&sound->data);
    av_frame_free(&sound->frame);
    av_packet_free(&sound->packet);
    avcodec_free_context(&sound->codec);
    avformat_close_input(&sound->format);
    if (sound->io)
        av_freep(&sound->io->buffer);
    avio_context_free(&sound->io);
    av_free(sound);
}
