//! Ревербератор в звуке: время затухания, плотность и ширина отзвука, громкость, ручки. И как он
//! ведёт себя в цепочке дорожки: блоки любой длины, пуск с любого места, хвост в готовом файле.

mod common;

use common::{bank, import, left, mix, mix_in_blocks, noise, peak, right, run, scratch, sine, write_wav};
use mixpilot_editor_audio::fft::fft;
use mixpilot_editor_audio::{
    render_to_file, reverb_top_decay, Chain, Coefficients, Mixer, RenderSpec, SampleFormat, WavFile,
};
use mixpilot_editor_core::{
    Action, Band, BandKind, Compressor, DeEsser, Effect, EffectId, EffectKind, Limiter, Project, Reverb,
    ReverbKind, Time, TrackId,
};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32};

const RATE: u32 = 48_000;

fn frames_at(rate: u32, seconds: f64) -> usize {
    (seconds * f64::from(rate)).round() as usize
}

fn frames(seconds: f64) -> usize {
    frames_at(RATE, seconds)
}

/// Отношение мощностей в децибелах.
fn db(ratio: f64) -> f64 {
    10.0 * ratio.max(1e-300).log10()
}

fn power(samples: &[f64]) -> f64 {
    samples.iter().map(|x| x * x).sum::<f64>() / samples.len().max(1) as f64
}

fn wide(samples: &[f32]) -> Vec<f64> {
    samples.iter().map(|s| f64::from(*s)).collect()
}

fn stereo(mono: &[f32]) -> Vec<f32> {
    mono.iter().flat_map(|v| [*v, *v]).collect()
}

/// Только отзвук, без предзадержки и среза низа: так видно само помещение.
fn wet(kind: ReverbKind) -> Reverb {
    Reverb {
        predelay_ms: 0.0,
        low_cut_hz: 20.0,
        mix: 1.0,
        ..kind.usual()
    }
}

fn chain(reverb: Reverb, rate: u32) -> Chain {
    let effect = Effect {
        id: EffectId(1),
        enabled: true,
        kind: EffectKind::Reverb(reverb),
    };
    Chain::new([&effect], rate)
}

/// Пропустить стерео через ревербератор.
fn through(reverb: Reverb, rate: u32, io: &[f32]) -> Vec<f32> {
    let mut chain = chain(reverb, rate);
    let mut out = io.to_vec();
    for block in out.chunks_mut(4096) {
        chain.process(block);
    }
    out
}

/// Отклик на щелчок в обоих каналах: левый и правый канал выхода за `seconds` секунд.
fn click(reverb: Reverb, rate: u32, seconds: f64) -> (Vec<f64>, Vec<f64>) {
    let mut io = vec![0.0f32; frames_at(rate, seconds) * 2];
    io[0] = 1.0;
    io[1] = 1.0;
    let out = through(reverb, rate, &io);
    (wide(&left(&out)), wide(&right(&out)))
}

/// Кривая спада энергии (интеграл Шрёдера), дБ: сколько энергии отклика ещё впереди.
fn decay_curve(response: &[f64]) -> Vec<f64> {
    let mut ahead = 0.0;
    let mut curve = vec![0.0; response.len()];
    for (at, x) in response.iter().enumerate().rev() {
        ahead += x * x;
        curve[at] = ahead;
    }
    let total = curve[0];
    curve.iter().map(|e| db(e / total)).collect()
}

/// Время затухания на 60 дБ по наклону кривой спада между `from` и `to` дБ (прямая по наименьшим
/// квадратам).
fn decay_time(curve: &[f64], rate: u32, from: f64, to: f64) -> f64 {
    let a = curve
        .iter()
        .position(|v| *v <= from)
        .expect("кривая не дошла до начала отрезка");
    let b = curve
        .iter()
        .position(|v| *v <= to)
        .expect("кривая не дошла до конца отрезка");
    assert!(b > a + 2);
    let n = (b - a) as f64;
    let (mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0);
    for (at, y) in curve.iter().enumerate().take(b).skip(a) {
        let x = at as f64 / f64::from(rate);
        sx += x;
        sy += y;
        sxx += x * x;
        sxy += x * y;
    }
    -60.0 / ((n * sxy - sx * sy) / (n * sxx - sx * sx))
}

/// Полоса шириной в октаву вокруг `freq`: срез четвёртого порядка с каждой стороны.
fn octave(samples: &[f64], freq: f32, rate: u32) -> Vec<f64> {
    let mut out = samples.to_vec();
    for (kind, edge) in [
        (BandKind::HighPass, freq / 1.414),
        (BandKind::LowPass, freq * 1.414),
    ] {
        let c = Coefficients::band(&Band::new(kind, edge), f64::from(rate));
        for _ in 0..2 {
            let mut z = [0.0f64; 2];
            for s in out.iter_mut() {
                let y = c.b0 * *s + z[0];
                z[0] = c.b1 * *s - c.a1 * y + z[1];
                z[1] = c.b2 * *s - c.a2 * y;
                *s = y;
            }
        }
    }
    out
}

/// Время затухания отклика в октаве вокруг `freq`.
fn band_decay(response: &[f64], freq: f32, rate: u32) -> f64 {
    decay_time(&decay_curve(&octave(response, freq, rate)), rate, -5.0, -35.0)
}

/// Плотность отражений (Абель и Хуан): какая доля сэмплов окна лежит дальше одного отклонения,
/// рядом с той же долей у шума. У плотного отзвука — около единицы, у редких отражений — около
/// нуля.
fn echo_density(response: &[f64]) -> f64 {
    let sigma = power(response).sqrt();
    if sigma == 0.0 {
        return 0.0;
    }
    let outside = response.iter().filter(|x| x.abs() > sigma).count() as f64 / response.len() as f64;
    outside / 0.3173
}

/// Наибольшая похожесть звука на самого себя со сдвигом от `from` до `to` сэмплов, от 0 до 1, и
/// сам этот сдвиг. У шума она около нуля, у повтора (эха) заметно больше.
fn worst_repeat(samples: &[f64], from: usize, to: usize) -> (f64, usize) {
    let size = (samples.len() + to).next_power_of_two();
    let mut re = samples.to_vec();
    re.resize(size, 0.0);
    let mut im = vec![0.0; size];
    fft(&mut re, &mut im);
    // спектр мощности, а из него преобразованием Фурье — похожесть на каждом сдвиге
    for (r, i) in re.iter_mut().zip(im.iter_mut()) {
        *r = *r * *r + *i * *i;
        *i = 0.0;
    }
    fft(&mut re, &mut im);
    let energy = re[0];
    (from..to)
        .map(|lag| ((re[lag] / energy).abs(), lag))
        .fold((0.0, 0), |worst, now| if now.0 > worst.0 { now } else { worst })
}

/// Проект из одной моно-записи `samples` с начала ленты.
fn project_of(dir: &Path, samples: &[f32]) -> (Project, TrackId) {
    let path = dir.join("a.wav");
    write_wav(&path, RATE, 1, SampleFormat::Float32, samples);
    let mut project = Project::new(RATE);
    let (_, track) = import(&mut project, &path, Time::ZERO, None);
    (project, track)
}

fn add_effect(project: &mut Project, track: TrackId, effect: EffectKind) -> EffectId {
    run(
        project,
        Action::AddEffect {
            chain: track.into(),
            effect,
            index: None,
        },
    )
    .effect
    .unwrap()
}

/// «Речь»: шум, громкость которого ходит слогами, с `from` до `to` секунд; вокруг тишина.
fn speech(seed: u32, count: usize, from: f64, to: f64) -> Vec<f32> {
    let mut out = noise(seed, count, 24);
    let mut smooth = 0.0f32;
    for (n, v) in out.iter_mut().enumerate() {
        smooth += 0.2 * (*v - smooth);
        let t = n as f64 / f64::from(RATE);
        let syllable = if (from..to).contains(&t) {
            0.55 + 0.45 * (2.0 * std::f64::consts::PI * 3.3 * (t - from)).sin()
        } else {
            0.0
        };
        *v = smooth * 1.6 * syllable as f32;
    }
    out
}

fn max_difference(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).fold(0.0f32, |m, (x, y)| m.max((x - y).abs()))
}

// ------------------------------------------------------------- помещение

#[test]
fn the_tail_lasts_as_long_as_the_knob_says() {
    let cases = [
        (ReverbKind::Room, ReverbKind::Room.usual().decay_sec),
        (ReverbKind::Hall, ReverbKind::Hall.usual().decay_sec),
        (ReverbKind::Plate, ReverbKind::Plate.usual().decay_sec),
        (ReverbKind::Room, 2.0),
        (ReverbKind::Hall, 0.8),
        (ReverbKind::Plate, 3.5),
    ];
    for (kind, decay) in cases {
        let settings = Reverb {
            decay_sec: decay,
            ..wet(kind)
        };
        let (response, _) = click(settings, RATE, f64::from(decay) * 0.95 + 0.25);
        // середина: ниже частоты, с которой верх гаснет быстрее
        let got = band_decay(&response, 500.0, RATE);
        assert!(
            (got / f64::from(decay) - 1.0).abs() < 0.08,
            "{kind:?}, время {decay} с: в середине отзвук затихает за {got:.2} с"
        );
    }
}

#[test]
fn the_top_dies_faster_and_the_knob_moves_the_border() {
    for kind in ReverbKind::ALL {
        let settings = wet(kind);
        let decay = f64::from(settings.decay_sec);
        let (response, _) = click(settings, RATE, decay * 0.95 + 0.25);
        let (middle, top) = (
            band_decay(&response, 500.0, RATE),
            band_decay(&response, 11_000.0, RATE),
        );
        assert!(
            top < middle * 0.8,
            "{kind:?}: середина {middle:.2} с, верх {top:.2} с"
        );
        // но и верх не обрывается: помещение не глухое
        assert!(
            top > middle * 0.2,
            "{kind:?}: середина {middle:.2} с, верх {top:.2} с"
        );
    }
    // ручка на самом верху: полоса 4 кГц гаснет почти как середина; ручка на 1 кГц — в разы быстрее
    let open = Reverb {
        damping_hz: 20_000.0,
        ..wet(ReverbKind::Hall)
    };
    let dark = Reverb {
        damping_hz: 1000.0,
        ..wet(ReverbKind::Hall)
    };
    let decay = f64::from(open.decay_sec);
    // время верха, по которому окно рисует, как гаснет отзвук
    let promised = f64::from(reverb_top_decay(&dark));
    let (open, _) = click(open, RATE, decay * 0.95 + 0.25);
    let (dark, _) = click(dark, RATE, decay * 0.95 + 0.25);
    let (open, dark) = (band_decay(&open, 4000.0, RATE), band_decay(&dark, 4000.0, RATE));
    assert!(open > decay * 0.8, "{open:.2}");
    assert!(dark < decay * 0.45 && dark > decay * 0.25, "{dark:.2}");
    assert!(
        (dark - promised).abs() < promised * 0.15,
        "верх гаснет за {dark:.2} с, а окно рисует {promised:.2} с"
    );
}

#[test]
fn the_reverb_is_dense_from_the_first_milliseconds_and_never_repeats() {
    for kind in ReverbKind::ALL {
        let settings = wet(kind);
        let decay = f64::from(settings.decay_sec);
        let (response, _) = click(settings, RATE, decay + 0.6);
        // плотность окнами по 20 мс: с самого начала отзвук ближе к шуму, чем к отдельным
        // отражениям. Зал начинается мягче: его первые отражения реже, как в большом помещении
        for ms in [0, 10, 20, 40, 80, 160, 320] {
            let at = frames(f64::from(ms) / 1000.0);
            let density = echo_density(&response[at..at + frames(0.02)]);
            let dense = if kind == ReverbKind::Hall && ms < 80 {
                0.5
            } else {
                0.8
            };
            assert!(density > dense, "{kind:?}: на {ms} мс плотность {density:.2}");
        }
        // повторы: хвост выравнивается по громкости (окно 20 мс) и сравнивается сам с собой
        let (from, len) = (frames(0.12), frames((decay * 0.8).min(1.5)));
        let half = frames(0.01);
        let flat: Vec<f64> = (from..from + len)
            .map(|at| response[at] / power(&response[at - half..at + half]).sqrt().max(1e-30))
            .collect();
        let (repeat, lag) = worst_repeat(&flat, frames(0.002), frames(0.3).min(len / 2));
        assert!(
            repeat < 0.15,
            "{kind:?}: хвост повторяет себя через {:.1} мс, похожесть {repeat:.2}",
            lag as f64 / f64::from(RATE) * 1000.0
        );
    }
}

#[test]
fn each_ear_hears_its_own_tail_of_the_same_loudness() {
    for kind in ReverbKind::ALL {
        let settings = wet(kind);
        let seconds = f64::from(settings.decay_sec) * 0.6 + 0.3;
        let (l, r) = click(settings, RATE, seconds);
        let from = frames(0.1);
        let (l, r) = (&l[from..], &r[from..]);
        let alike =
            l.iter().zip(r).map(|(a, b)| a * b).sum::<f64>() / (power(l) * power(r)).sqrt() / l.len() as f64;
        let balance = db(power(l) / power(r));
        let sum: Vec<f64> = l.iter().zip(r).map(|(a, b)| a + b).collect();
        let mono = db(power(&sum) / (power(l) + power(r)));
        // хвост широкий: уши слышат разное
        assert!(alike.abs() < 0.15, "{kind:?}: {alike:.3}");
        // но одинаково громко
        assert!(balance.abs() < 1.0, "{kind:?}: {balance:.2} дБ");
        // и в моно отзвук не пропадает
        assert!(mono.abs() < 1.0, "{kind:?}: {mono:.2} дБ");

        // звук только в левом канале: отзвук всё равно в обоих ушах
        let mut io = vec![0.0f32; frames(seconds) * 2];
        io[0] = 1.0;
        let out = through(settings, RATE, &io);
        let (l, r) = (wide(&left(&out)), wide(&right(&out)));
        let lean = db(power(&l[from..]) / power(&r[from..]));
        assert!(lean.abs() < 1.5, "{kind:?}: {lean:.2} дБ");
    }
}

#[test]
fn a_steady_sound_gets_a_reverb_as_loud_as_itself() {
    for kind in ReverbKind::ALL {
        let settings = wet(kind);
        // отзвук набирается за время затухания; меряем две секунды после этого
        let (build, measure) = (frames(f64::from(settings.decay_sec) + 0.5), frames(2.0));
        let dry = stereo(&noise(77, build + measure, 24));
        let out = through(settings, RATE, &dry);
        for (name, ear) in [("левое", left as fn(&[f32]) -> Vec<f32>), ("правое", right)] {
            let got = db(power(&wide(&ear(&out))[build..]) / power(&wide(&ear(&dry))[build..]));
            assert!(got.abs() < 0.6, "{kind:?}, {name} ухо: {got:+.2} дБ");
        }
    }
}

// ------------------------------------------------------------- ручки

#[test]
fn the_mix_knob_goes_from_the_dry_sound_to_the_reverb_alone() {
    let dry = stereo(&speech(5, frames(1.0), 0.05, 0.9));
    for kind in ReverbKind::ALL {
        let usual = kind.usual();
        // доля 0: каждый сэмпл на месте
        assert_eq!(through(Reverb { mix: 0.0, ..usual }, RATE, &dry), dry, "{kind:?}");
        // между краями прямой звук и отзвук складываются по доле
        let full = through(Reverb { mix: 1.0, ..usual }, RATE, &dry);
        let quarter = through(Reverb { mix: 0.25, ..usual }, RATE, &dry);
        let want: Vec<f32> = dry.iter().zip(&full).map(|(d, w)| 0.75 * d + 0.25 * w).collect();
        let diff = max_difference(&quarter, &want);
        assert!(diff < 1e-6, "{kind:?}: {diff}");
        // прямой звук идёт без задержки: первый же сэмпл на месте
        let first = dry.iter().position(|s| *s != 0.0).unwrap();
        assert_eq!(quarter[first], 0.75 * dry[first]);
    }
}

#[test]
fn the_predelay_holds_the_reverb_back() {
    for kind in ReverbKind::ALL {
        let at_once = click(wet(kind), RATE, 0.4).0;
        let start = at_once.iter().position(|x| *x != 0.0).unwrap();
        // без предзадержки отзвук начинается через считанные миллисекунды
        assert!(
            start < frames(0.006),
            "{kind:?}: отзвук начался на сэмпле {start}"
        );
        for ms in [40.0f32, 200.0] {
            let held = click(
                Reverb {
                    predelay_ms: ms,
                    ..wet(kind)
                },
                RATE,
                0.4 + f64::from(ms) / 1000.0,
            )
            .0;
            let shift = frames(f64::from(ms) / 1000.0);
            // до предзадержки — полная тишина, а дальше тот же отзвук, сдвинутый ровно на неё
            assert!(held[..shift].iter().all(|x| *x == 0.0), "{kind:?}, {ms} мс");
            assert_eq!(&held[shift..], &at_once[..], "{kind:?}, {ms} мс");
        }
    }
}

#[test]
fn the_low_cut_keeps_the_bottom_out_of_the_reverb() {
    let settings = wet(ReverbKind::Room);
    let cut = Reverb {
        low_cut_hz: 600.0,
        ..settings
    };
    let level = |reverb: Reverb, freq: f64| {
        let tone = stereo(&sine(RATE, freq, frames(1.5), 0.25));
        db(power(&wide(&left(&through(reverb, RATE, &tone)))[frames(1.2)..]))
    };
    // срез второго порядка: на декаду ниже — минус 40 дБ
    let low = level(cut, 60.0) - level(settings, 60.0);
    assert!((low + 40.0).abs() < 1.0, "60 Гц: {low:.1} дБ");
    // а выше среза отзвук тот же
    let high = level(cut, 3000.0) - level(settings, 3000.0);
    assert!(high.abs() < 0.1, "3 кГц: {high:.2} дБ");
}

#[test]
fn the_room_is_the_same_at_any_project_rate() {
    for kind in [ReverbKind::Room, ReverbKind::Plate] {
        let settings = wet(kind);
        let decay = f64::from(settings.decay_sec);
        let mut levels = Vec::new();
        for rate in [44_100u32, 48_000, 96_000] {
            let (response, _) = click(settings, rate, decay * 0.95 + 0.25);
            let got = band_decay(&response, 500.0, rate);
            assert!(
                (got / decay - 1.0).abs() < 0.08,
                "{kind:?} на {rate} Гц: отзвук затихает за {got:.2} с вместо {decay:.2}"
            );
            // громкость отзвука на шуме в полосе от 350 до 1400 Гц: от частоты проекта не зависит
            let build = frames_at(rate, decay + 0.5);
            let dry = stereo(&noise(91, build + frames_at(rate, 1.5), 24));
            let out = through(settings, rate, &dry);
            let band =
                |io: &[f32]| power(&octave(&octave(&wide(&left(io)), 500.0, rate), 1000.0, rate)[build..]);
            levels.push(db(band(&out) / band(&dry)));
        }
        let (low, high) = levels
            .iter()
            .fold((f64::MAX, f64::MIN), |(low, high), v| (low.min(*v), high.max(*v)));
        assert!(high - low < 1.0, "{kind:?}: {levels:.2?}");
    }
}

#[test]
fn the_reverb_stays_in_bounds_at_the_ends_of_its_knobs() {
    // самое долгое и самое открытое помещение на громком шуме
    let longest = Reverb {
        kind: ReverbKind::Hall,
        decay_sec: 10.0,
        predelay_ms: 200.0,
        low_cut_hz: 20.0,
        damping_hz: 20_000.0,
        mix: 1.0,
    };
    let (sound, silence) = (frames(4.0), frames(3.0));
    let mut io = stereo(&noise(13, sound, 24));
    io.resize((sound + silence) * 2, 0.0);
    let out = through(longest, RATE, &io);
    assert!(out.iter().all(|s| s.is_finite()));
    // шум с пиком 0,5: отзвук громче его самого, но не растёт без конца
    assert!(peak(&out) < 4.0, "{}", peak(&out));
    // после звука отзвук гаснет на 6 дБ в секунду: за две секунды — на 12 дБ
    let l = wide(&left(&out));
    let level = |from: f64| db(power(&l[frames(from)..frames(from + 0.5)]));
    let fall = level(6.5) - level(4.5);
    assert!((fall + 12.0).abs() < 1.5, "{fall:.1} дБ");

    // самое короткое и самое глухое
    let shortest = Reverb {
        kind: ReverbKind::Plate,
        decay_sec: 0.2,
        predelay_ms: 0.0,
        low_cut_hz: 1000.0,
        damping_hz: 1000.0,
        mix: 1.0,
    };
    let mut io = stereo(&noise(14, frames(1.0), 24));
    io.resize(frames(2.0) * 2, 0.0);
    let out = through(shortest, RATE, &io);
    assert!(out.iter().all(|s| s.is_finite()));
    assert!(peak(&out) < 1.0, "{}", peak(&out));
    // через секунду после звука — тишина без остатка
    assert!(out[frames(1.9) * 2..].iter().all(|s| s.abs() < 1e-9));
}

// ------------------------------------------------------------- в цепочке дорожки

/// Дорожка с речью и цепочкой голоса: компрессор, де-эссер, ревербератор, лимитер.
fn voice_chain(dir: &Path, seconds: f64, reverb: Reverb) -> (Project, TrackId, EffectId) {
    let input = speech(21, frames(seconds), 0.3, seconds - 0.2);
    let (mut project, track) = project_of(dir, &input);
    add_effect(
        &mut project,
        track,
        EffectKind::Compressor(Compressor {
            threshold_db: -30.0,
            ..Compressor::default()
        }),
    );
    add_effect(&mut project, track, EffectKind::DeEsser(DeEsser::default()));
    let id = add_effect(&mut project, track, EffectKind::Reverb(reverb));
    add_effect(
        &mut project,
        track,
        EffectKind::Limiter(Limiter {
            gain_db: 12.0,
            ..Limiter::default()
        }),
    );
    (project, track, id)
}

#[test]
fn the_voice_chain_sounds_the_same_in_blocks_of_any_length() {
    let dir = scratch("reverb-blocks");
    let (project, _, _) = voice_chain(&dir, 1.5, ReverbKind::Room.usual());
    let bank = bank(&project);
    let count = frames(2.0);
    let whole = mix(&project, &bank, RATE, 0, count);
    for sizes in [&[1usize, 7, 333, 4096, 1000][..], &[8192], &[517]] {
        assert_eq!(
            mix_in_blocks(&project, &bank, RATE, 0, count, sizes),
            whole,
            "блоки {sizes:?}"
        );
    }
    // и с середины: разгон цепочки один и тот же, как бы ни резался звук после него
    let from = frames(0.9) as i64;
    let rest = count - from as usize;
    assert_eq!(
        mix_in_blocks(&project, &bank, RATE, from, rest, &[300, 2000]),
        mix(&project, &bank, RATE, from, rest)
    );
}

#[test]
fn playing_from_any_place_sounds_like_playing_through() {
    let dir = scratch("reverb-start");
    let (project, _, _) = voice_chain(&dir, 2.0, ReverbKind::Room.usual());
    let bank = bank(&project);
    let count = frames(2.8);
    let through = mix(&project, &bank, RATE, 0, count);
    // второе место — уже за концом записи: там звучит один хвост, и он тот же
    for start in [frames(1.3) + 11, frames(2.1)] {
        let len = frames(0.5);
        let from_here = mix(&project, &bank, RATE, start as i64, len);
        let heard = peak(&from_here);
        assert!(heard > 1e-3, "с кадра {start} ничего не слышно: {heard}");
        let diff = max_difference(&from_here, &through[start * 2..(start + len) * 2]);
        assert!(
            diff < 1e-3,
            "с кадра {start}: расхождение {diff} при пике {heard}"
        );
    }
    // перескок во время игры — то же, что пуск с нового места
    let mut mixer = Mixer::new(RATE);
    let mut played = vec![0.0f32; frames(0.5) * 2];
    mixer.render(&project, &bank, 0, &mut played);
    let (start, len) = (frames(1.6), frames(0.3));
    let mut jumped = vec![0.0f32; len * 2];
    mixer.render(&project, &bank, start as i64, &mut jumped);
    assert_eq!(jumped, mix(&project, &bank, RATE, start as i64, len));
}

/// Воспроизведение разгоняет хвост ревербератора не дольше полсекунды: пуск не ждёт. Пока весь
/// звук перед местом пуска помещается в разгон, слышно то же самое; дальше в первые мгновения
/// не хватает только отзвука давнего звука.
#[test]
fn a_quick_start_warms_the_reverb_on_the_last_second() {
    let dir = scratch("reverb-quick");
    let long = Reverb {
        decay_sec: 4.0,
        mix: 0.5,
        ..ReverbKind::Hall.usual()
    };
    let (project, _, _) = voice_chain(&dir, 4.0, long);
    let bank = bank(&project);
    let quick = |start: usize, len: usize| {
        let mut mixer = Mixer::new(RATE);
        mixer.set_quick_start(true);
        let mut out = vec![0.0f32; len * 2];
        mixer.render(&project, &bank, start as i64, &mut out);
        out
    };
    // речь начинается на 0,3 с: при пуске с 1,2 с в разгон попадает вся
    let (start, len) = (frames(1.2), frames(0.3));
    assert_eq!(quick(start, len), mix(&project, &bank, RATE, start as i64, len));
    // при пуске с 3,5 с первые две секунды речи в разгон не попали: их отзвука нет, а он к этому
    // месту и так затих на 15 дБ и больше
    let (start, len) = (frames(3.5), frames(0.3));
    let (fast, exact) = (quick(start, len), mix(&project, &bank, RATE, start as i64, len));
    let diff = max_difference(&fast, &exact);
    assert!(diff > 0.0);
    assert!(
        diff < 0.1 * peak(&exact),
        "расхождение {diff} при пике {}",
        peak(&exact)
    );
    // перескок при быстром пуске — тот же быстрый пуск
    let mut mixer = Mixer::new(RATE);
    mixer.set_quick_start(true);
    let mut played = vec![0.0f32; frames(0.2) * 2];
    mixer.render(&project, &bank, 0, &mut played);
    let mut jumped = vec![0.0f32; len * 2];
    mixer.render(&project, &bank, start as i64, &mut jumped);
    assert_eq!(jumped, fast);
}

#[test]
fn the_ready_file_carries_the_tail_of_the_reverb() {
    let dir = scratch("reverb-render");
    let reverb = Reverb {
        predelay_ms: 20.0,
        ..ReverbKind::Room.usual()
    };
    let (project, _, _) = voice_chain(&dir, 1.0, reverb);
    let bank = bank(&project);
    // файл длиннее ленты на хвост ревербератора
    let tape = frames(1.0);
    let count = project.sound_end().to_frames_ceil(RATE) as usize;
    assert_eq!(count, tape + frames(f64::from(reverb.decay_sec) + 0.02 + 0.1));
    let spec = RenderSpec {
        format: SampleFormat::Float32,
        ..RenderSpec::whole_project(&project, dir.join("out.wav"))
    };
    let report = render_to_file(
        &project,
        &bank,
        &spec,
        &AtomicU32::new(0),
        &AtomicBool::new(false),
    )
    .unwrap()
    .unwrap();
    assert_eq!(report.frames, count as u64);
    let file = WavFile::open(&dir.join("out.wav")).unwrap();
    let mut written = vec![0.0f32; count * 2];
    assert_eq!(file.read(0, &mut written, &mut Vec::new()).unwrap(), count);
    assert_eq!(written, mix(&project, &bank, RATE, 0, count));
    // после конца записи хвост слышен, а к концу файла он затих: стал тише на 50 дБ и больше
    let after = |from: usize, len: usize| peak(&written[from * 2..(from + len) * 2]);
    let (start, end) = (
        after(tape, frames(0.05)),
        after(count - frames(0.05), frames(0.05)),
    );
    assert!(start > 0.003, "{start}");
    assert!(
        end < start * 0.003,
        "в начале хвоста {start}, в конце файла {end}"
    );

    // выключенный ревербератор хвоста не даёт: файл по длине ленты
    let mut dry = project.clone();
    let (track, effect) = (dry.tracks[0].id, dry.tracks[0].fx[2].id);
    run(
        &mut dry,
        Action::SetEffectEnabled {
            chain: track.into(),
            effect,
            enabled: false,
        },
    );
    assert_eq!(dry.sound_end(), dry.end());
}

#[test]
fn the_reverb_knobs_are_heard_while_the_sound_goes() {
    let dir = scratch("reverb-live");
    let (mut project, track, effect) = voice_chain(&dir, 2.0, wet(ReverbKind::Room));
    // без лимитера: слушаем сам ревербератор
    let limiter = project.tracks[0].fx[3].id;
    run(
        &mut project,
        Action::RemoveEffect {
            chain: track.into(),
            effect: limiter,
        },
    );
    let bank = bank(&project);
    let (first, len) = (frames(1.0), frames(0.25));
    let play = |mixer: &mut Mixer, project: &Project, from: usize| {
        let mut out = vec![0.0f32; len * 2];
        mixer.render(project, &bank, from as i64, &mut out);
        out
    };
    let set = |project: &Project, reverb: Reverb| {
        let mut edited = project.clone();
        run(
            &mut edited,
            Action::SetReverb {
                chain: track.into(),
                effect,
                reverb,
            },
        );
        edited
    };
    let mut mixer = Mixer::new(RATE);
    let mut head = vec![0.0f32; first * 2];
    mixer.render(&project, &bank, 0, &mut head);
    let straight = play(&mut mixer.clone(), &project, first);

    // доля: помещение то же, хвост не начинается заново — отзвук просто стал вдвое тише
    let half = set(
        &project,
        Reverb {
            mix: 0.5,
            ..wet(ReverbKind::Room)
        },
    );
    let dry = {
        let mut bare = project.clone();
        run(
            &mut bare,
            Action::SetEffectEnabled {
                chain: track.into(),
                effect,
                enabled: false,
            },
        );
        mix(&bare, &bank, RATE, first as i64, len)
    };
    let got = play(&mut mixer.clone(), &half, first);
    let want: Vec<f32> = dry
        .iter()
        .zip(&straight)
        .map(|(d, w)| 0.5 * d + 0.5 * w)
        .collect();
    let diff = max_difference(&got, &want);
    assert!(diff < 1e-5, "доля: {diff}");

    // время: память помещения остаётся, звук идёт дальше без скачка
    let longer = set(
        &project,
        Reverb {
            decay_sec: 3.0,
            ..wet(ReverbKind::Room)
        },
    );
    let got = play(&mut mixer.clone(), &longer, first);
    let step = (got[0] - straight[0]).abs().max((got[1] - straight[1]).abs());
    assert!(step < 1e-3, "время: первый сэмпл ушёл на {step}");
    assert_ne!(got, straight);

    // другой вид — другое помещение: оно начинается с тишины
    let plate = set(&project, wet(ReverbKind::Plate));
    let got = play(&mut mixer.clone(), &plate, first);
    assert_eq!(&got[..2], &[0.0, 0.0]);
    assert!(peak(&got) > 0.01);
}
