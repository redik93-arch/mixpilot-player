/* Прослойка между FFmpeg и Rust: открыть файл, узнать, какой в нём звук, и читать его кусками.
 *
 * Программа видит только эти функции. Файл читает она сама и отдаёт сюда байты: FFmpeg ничего не
 * открывает ни на диске, ни в сети. */

#ifndef MIXPILOT_SOUND_H
#define MIXPILOT_SOUND_H

#include <stdint.h>

/* Чем кончилось открытие файла. */
enum {
    MP_OK = 0,
    /* Не звук и не видео, или заголовок испорчен. */
    MP_NOT_SOUND = 1,
    /* Файл разобран, но звука в нём нет: видео без звука, картинка. */
    MP_NO_SOUND = 2,
    /* Звук есть, но сжат тем, чего эта сборка не знает. Имя — в `codec`. */
    MP_NO_DECODER = 3,
    /* Звук зашифрован: покупка с защитой от копирования. */
    MP_PROTECTED = 4,
    /* Звук есть, но ни одного целого куска не нашлось. */
    MP_DAMAGED = 5,
    /* Не хватило памяти. */
    MP_NO_MEMORY = 6,
    /* Программа не смогла прочитать файл. */
    MP_READ_FAILED = 7
};

/* Какими числами отдаются сэмплы. */
enum {
    MP_S16 = 0, /* целые, 16 бит */
    MP_S24 = 1, /* целые, 24 бита в старших разрядах 32-битного числа */
    MP_F32 = 2  /* с плавающей точкой, 32 бита */
};

/* Прочитать до `size` байтов. Возвращает, сколько прочитано; 0 — конец файла, меньше нуля — ошибка. */
typedef int (*MpRead)(void *file, uint8_t *buffer, int size);
/* Встать на `offset` от начала файла. Возвращает новое место; меньше нуля — ошибка. */
typedef int64_t (*MpSeek)(void *file, int64_t offset);
/* Длина файла; меньше нуля — неизвестна. */
typedef int64_t (*MpSize)(void *file);

typedef struct MpInfo {
    /* Каким звук отдаётся. */
    int32_t rate;
    int32_t channels;
    int32_t samples;
    /* Каким он лежит в файле. */
    int32_t file_rate;
    int32_t file_channels;
    /* Кадров в файле по его заголовку, на частоте `rate`; меньше нуля — неизвестно. Настоящая длина
     * видна, только когда файл прочитан. */
    int64_t frames;
    char container[32];
    char codec[32];
} MpInfo;

typedef struct MpSound MpSound;

/* Открыть файл. `name` — его имя: некоторые форматы узнаются только по расширению. `info` заполняется
 * при успехе, а при MP_NO_DECODER и MP_PROTECTED — только `container` и `codec`. */
int mp_sound_open(void *file, MpRead read, MpSeek seek, MpSize size, const char *name, MpSound **sound,
                  MpInfo *info);

/* Следующий кусок звука: кадры подряд, в каждом по сэмплу на канал. Возвращает число кадров, 0 — звук
 * кончился, меньше нуля — ошибка MP_*, со знаком минус. Память `data` живёт до следующего вызова. */
int mp_sound_next(MpSound *sound, const uint8_t **data);

/* Сколько кадров тишины встало на место испорченных кусков. */
int64_t mp_sound_damaged(const MpSound *sound);

void mp_sound_close(MpSound *sound);

#endif
