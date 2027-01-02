//! 곡에 적힌 것이 꼭 그 샘플에서 울리는지 본다.

mod common;

use common::{BEAT, Log, PATTERN, Played, Rig, asset, click, four_on_the_floor, samplers, song};
use tunedora_base::{Sample, Tempo, Ticks};
use tunedora_engine::TransportCmd;
use tunedora_engine::beat::{BeatClock, Swing};
use tunedora_model::{ClipSource, Project};

/// 1단계 합격 기준 4. 1,000박을 틀어 킥이 시작한 샘플이 모두 계산한 자리와 같은지 본다
#[test]
fn a_thousand_beats_never_slip() {
    for mode in [None, Some(PATTERN)] {
        for (rate, bpm) in [(48_000, 120.0), (48_000, 124.0), (44_100, 127.5)] {
            // 장치마다 다를 블록 길이. 마지막 것은 엔진이 나눠서 만든다
            for (block, beats) in [(480, 1000), (64, 40), (441, 40), (3000, 40)] {
                let project = four_on_the_floor(bpm);
                let mut r = Rig::new(&project, rate, samplers());
                r = r.with_sound(5, &click(rate)).ready();
                if let Some(m) = mode {
                    r.transport(TransportCmd::Mode(m));
                }
                r.transport(TransportCmd::Play);
                let total = (f64::from(beats) * f64::from(rate) * 60.0 / bpm) as usize;
                let out = r.run(total, block);
                let hits = out.iter().enumerate().filter(|(_, s)| **s == 1.0);
                let found: Vec<usize> = hits.map(|(n, _)| n).collect();
                assert_eq!(found.len(), beats as usize, "{rate} {bpm} {block}");
                // 패턴만 틀면 한 바퀴의 길이가 늘 같은 샘플 수다
                let clock = BeatClock {
                    rate,
                    tempo: Tempo::from_bpm(bpm).unwrap(),
                };
                let at = |beat: u64| match mode {
                    None => clock.sample_at(beat * BEAT),
                    Some(_) => beat * clock.sample_at(BEAT),
                };
                let want = (0..beats as u64).map(|b| at(b) as usize);
                assert!(found.into_iter().eq(want), "{rate} {bpm} {block} {mode:?}");
            }
        }
    }
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) % sides
    }
}

/// 아무렇게나 지은 곡
fn any_song(d: &mut Dice) -> Project {
    let list = |all: Vec<String>| all.join(",");
    let swing = |d: &mut Dice| d.roll(100) as f64 / 100.0;
    let channels = (10..13).map(|id| {
        let swing = swing(d) * 2.0;
        format!(r#"{{"id":{id},"name":"c","out":1,"swing":{swing}}}"#)
    });
    let channels = list(channels.collect());
    let mut note = 0;
    let patterns = (20..23).map(|id| {
        let len = 1260 * (1 + d.roll(60));
        let parts = (10..13).map(|channel| {
            let notes = (0..1 + d.roll(12)).map(|_| {
                note += 1;
                // 패턴보다 뒤에 있어 가려진 것도 있다
                let (at, len, key) = (d.roll(len + 3000), 1 + d.roll(30_000), d.roll(128));
                let muted = d.roll(8) == 0;
                format!(
                    r#"{{"id":{note},"at":{at},"len":{len},"key":{key},"vel":0.5,"muted":{muted}}}"#
                )
            });
            format!(r#"{{"id":{channel},"notes":[{}]}}"#, list(notes.collect()))
        });
        let parts = list(parts.collect());
        format!(r#"{{"id":{id},"name":"p","len":{len},"parts":[{parts}]}}"#)
    });
    let patterns = list(patterns.collect());
    let clips = (40..40 + 1 + d.roll(8)).map(|id| {
        let (at, pattern) = (d.roll(6 * BEAT), 20 + d.roll(3));
        let (from, len) = (d.roll(100_000), 1 + d.roll(4 * BEAT));
        let (lane, muted) = (30 + d.roll(2), d.roll(6) == 0);
        format!(
            r#"{{"id":{id},"lane":{lane},"at":{at},"muted":{muted},
            "source":{{"kind":"pattern","pattern":{pattern},"from":{from},"len":{len}}}}}"#
        )
    });
    let clips = list(clips.collect());
    let swing = swing(d);
    let rest = format!(
        r#","swing":{swing},"channels":[{channels}],"patterns":[{patterns}],"clips":[{clips}],
        "lanes":[{{"id":30,"name":"a"}},{{"id":31,"name":"b","muted":true}}]"#
    );
    song(90.0 + d.roll(900) as f64 / 7.0, "", &rest)
}

/// 곡에서 울려야 할 노트를 하나씩 느리게 센다. (켜는 샘플, 끄는 샘플, 건반)
fn by_hand(p: &Project, clock: BeatClock) -> Vec<Played> {
    let mut all = Vec::new();
    for (_, clip) in p.clips().iter() {
        let ClipSource::Pattern(c) = &clip.source else {
            continue;
        };
        if clip.muted || p.lanes().get(clip.lane).unwrap().muted {
            continue;
        }
        let pattern = p.patterns().get(c.pattern).unwrap();
        for (channel, part) in pattern.parts.iter() {
            let mix = p.channels().get(*channel).unwrap().swing;
            let swing = Swing::new(p.swing() * mix);
            for n in part
                .notes()
                .iter()
                .filter(|n| !n.muted && n.at < pattern.len)
            {
                for round in 0..=(c.from.0 + c.len.0) / pattern.len.0 {
                    let base = round * pattern.len.0;
                    let on = base
                        + swing
                            .play(n.at.0)
                            .min(pattern.len.0 - clock.ticks_in_sample());
                    let off = (base + swing.play(n.at.0 + n.len.0)).max(on);
                    let (first, last) = (c.from.0, c.from.0 + c.len.0);
                    if (first..last).contains(&on) {
                        let song = |t: u64| clock.sample_at(t - first + clip.at.0);
                        let on = song(on);
                        all.push((on, Some(song(off.min(last)).max(on + 1)), n.key));
                    }
                }
            }
        }
    }
    all.sort_unstable();
    all
}

#[test]
fn any_song_plays_exactly_what_is_written() {
    let mut total = 0;
    for seed in 1..=60 {
        let mut d = Dice(seed * 104_729);
        let project = any_song(&mut d);
        let clock = BeatClock {
            rate: 48_000,
            tempo: project.tempo(),
        };
        let want = by_hand(&project, clock);
        let log = Log::default();
        let mut r = Rig::new(&project, 48_000, log.instruments()).ready();
        let before = log.now();
        r.transport(TransportCmd::Play);
        r.run(
            clock.sample_at(20 * BEAT) as usize,
            1 + d.roll(1500) as usize,
        );
        let got = log.played(before);
        assert_eq!(got, want, "{seed}");
        total += got.len();
    }
    assert!(total > 2000, "{total}");
}

#[test]
fn seeking_and_looping_land_on_the_sample() {
    let project = four_on_the_floor(120.0);
    let mut r = Rig::new(&project, 48_000, samplers());
    r = r.with_sound(5, &click(48_000)).ready();
    let hits = |out: Vec<f32>| -> Vec<usize> {
        let hits = out.into_iter().enumerate().filter(|(_, s)| *s == 1.0);
        hits.map(|(n, _)| n).collect()
    };
    r.transport(TransportCmd::Seek(Ticks(BEAT / 2)));
    r.transport(TransportCmd::Play);
    assert_eq!(hits(r.run(48_000, 480)), [12_000, 36_000]);
    // 멈추면 마지막으로 옮겨 간 자리로 돌아간다
    r.transport(TransportCmd::Stop);
    r.run(480, 480);
    assert!(!r.meters.playing());
    assert_eq!(r.meters.position(), Ticks(BEAT / 2));
    // 한 박 반을 되풀이한다
    r.transport(TransportCmd::Loop(Some((Ticks(BEAT / 2), Ticks::beats(2)))));
    r.transport(TransportCmd::Play);
    assert_eq!(hits(r.run(3 * 36_000, 700)), [12_000, 48_000, 84_000]);
}

/// 일시정지는 그 자리에 남아 이어서 튼다. 친 노트를 또 치지도, 남은 노트를 빠뜨리지도 않는다
#[test]
fn pausing_goes_on_from_the_same_sample() {
    let project = four_on_the_floor(120.0);
    let mut r = Rig::new(&project, 48_000, samplers());
    r = r.with_sound(5, &click(48_000)).ready();
    let hits = |out: Vec<f32>| out.iter().filter(|s| **s == 1.0).count();
    r.transport(TransportCmd::Seek(Ticks::beats(1)));
    r.transport(TransportCmd::Play);
    // 둘째 박의 바로 앞에서 멈춘다
    assert_eq!(hits(r.run(24_000, 480)), 1);
    r.transport(TransportCmd::Pause);
    assert_eq!(hits(r.run(4_800, 480)), 0);
    assert!(!r.meters.playing());
    assert_eq!(r.meters.position(), Ticks::beats(2));
    r.transport(TransportCmd::Play);
    assert_eq!(hits(r.run(480, 480)), 1);
    // 친 바로 뒤에 멈췄다 틀어도 다시 치지 않는다
    r.transport(TransportCmd::Pause);
    r.run(480, 480);
    r.transport(TransportCmd::Play);
    assert_eq!(hits(r.run(24_000 - 960, 480)), 0);
    assert_eq!(hits(r.run(480, 480)), 0);
    assert_eq!(hits(r.run(480, 480)), 1);
    // 정지는 일시정지한 자리가 아니라 마지막으로 옮겨 간 자리로 간다
    r.transport(TransportCmd::Pause);
    r.transport(TransportCmd::Play);
    r.transport(TransportCmd::Stop);
    r.run(480, 480);
    assert_eq!(r.meters.position(), Ticks::beats(1));
}

/// 긴 노트 가운데에서 일시정지하면 그 자리에서 끄고, 이어 틀어도 다시 켜지 않는다
#[test]
fn pausing_ends_the_note_that_is_sounding() {
    let notes = format!(
        r#"[{{"id":1,"at":0,"len":{},"key":60,"vel":1.0}},
        {{"id":2,"at":{},"len":1000,"key":62,"vel":1.0}}]"#,
        BEAT * 3,
        BEAT * 3
    );
    let rest = format!(
        r#","channels":[{{"id":10,"name":"c","out":1,"source":{{"kind":"sample","asset":5}}}}],
        "assets":[{}],"patterns":[{{"id":20,"name":"p","len":{},"parts":[{{"id":10,"notes":{notes}}}]}}]"#,
        asset(5),
        BEAT * 4
    );
    let log = Log::default();
    let mut r = Rig::new(&song(120.0, "", &rest), 48_000, log.instruments()).ready();
    let before = log.now();
    r.transport(TransportCmd::Mode(PATTERN));
    r.transport(TransportCmd::Play);
    r.run(24_000, 480);
    r.transport(TransportCmd::Pause);
    r.run(9_600, 480);
    assert_eq!(log.played(before), [(0, Some(24_000), 60)]);
    r.transport(TransportCmd::Play);
    r.run(48_480, 480);
    // 멈춘 9,600샘플만큼만 늦다
    let played = log.played(before);
    assert_eq!(
        played.iter().map(|p| (p.0, p.2)).collect::<Vec<_>>(),
        [(0, 60), (81_600, 62)]
    );
}

/// 줄에 바로 놓은 소리는 멈춘 샘플에서 이어진다
#[test]
fn pausing_goes_on_in_the_middle_of_a_sound() {
    let rest = format!(
        r#","assets":[{}],
        "channels":[{{"id":10,"name":"c","out":1,"source":{{"kind":"sample","asset":5}}}}],
        "lanes":[{{"id":30,"name":"l"}}],
        "clips":[{{"id":40,"lane":30,"at":0,"source":{{"kind":"audio","channel":10,"from":0}}}}]"#,
        asset(5)
    );
    // 값이 곧 자리다
    let frames = (0..96_000).map(|n| [n as f32 / 96_000.0; 2]).collect();
    let sound = Sample {
        rate: 48_000,
        frames,
    };
    let mut r = Rig::new(&song(120.0, "", &rest), 48_000, samplers());
    r = r.with_sound(5, &sound).ready();
    r.transport(TransportCmd::Play);
    r.run(24_000, 480);
    r.transport(TransportCmd::Pause);
    assert!(r.run(4_800, 480)[480..].iter().all(|s| *s == 0.0));
    r.transport(TransportCmd::Play);
    let out = r.run(4_800, 480);
    for n in [480, 1_000, 4_799] {
        let want = (24_000 + n) as f32 / 96_000.0;
        assert!((out[n] - want).abs() < 1e-4, "{n}: {} {want}", out[n]);
    }
}
