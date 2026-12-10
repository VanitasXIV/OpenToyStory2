//! Sound output: the original's rules for which samples play, on which channel and how loud
//! (0x47DE50, 0x4A37E0, 0x4A3810, 0x4A3980, 0x4A3BE0), over a platform's audio through
//! [`AudioBackend`]. The desktop front end implements the backend with rodio; another
//! platform implements it with its own mixer.

use crate::audio::{Sample, SoundBank, positional};
use crate::music::Pcm;
use glam::Vec3;
use std::collections::HashMap;

/// A sample playing on the backend, as it numbers them. A number may be reused once
/// [`AudioBackend::playing`] has said it ended.
pub type Voice = u64;

/// What a platform's audio has to do for the engine.
pub trait AudioBackend {
    /// Starts mono `sample` at left and right `gains`, once or (`looped`) until stopped.
    /// `None` if it can't be played.
    fn start(&mut self, sample: &Sample, gains: [f32; 2], looped: bool) -> Option<Voice>;
    /// New left and right gains for a looped voice.
    fn set_gains(&mut self, voice: Voice, gains: [f32; 2]);
    fn stop(&mut self, voice: Voice);
    /// Whether `voice` is still sounding (false once ended or stopped, or if unknown).
    fn playing(&self, voice: Voice) -> bool;
    /// Loops music `pcm` at `volume`, in place of the music playing.
    fn start_music(&mut self, pcm: Pcm, volume: f32) -> Result<(), String>;
    fn pause_music(&mut self);
    fn resume_music(&mut self);
    /// The music's volume (0 while muted); `None` with no music.
    fn music_volume(&self) -> Option<f32>;
    fn set_music_volume(&mut self, volume: f32);
}

/// Ticks an owned sound keeps looping after the last time its owner played it.
pub const OWNED_TICKS: i32 = 0x10;
/// Owners of positional sounds: Buzz, things he moves (boxes, script objects), creatures.
pub const OWNER_BUZZ: u32 = 0;
pub const OWNER_OBJECT: u32 = 1;
pub const OWNER_CREATURES: u32 = 2;
/// The HUD's own sounds (owned sounds played with obj 0).
pub const OWNER_HUD: u32 = u32::MAX;

/// DirectSound buffers per sample slot (0x47DE50 loads six copies of each sample).
pub const BUFFERS_PER_SAMPLE: usize = 6;

/// The level's samples, mixed with the original's volume and pan.
pub struct Sound<B: AudioBackend> {
    pub backend: B,
    pub bank: SoundBank,
    /// The sound level (0x5028C8): 1.0 at the default.
    pub sfx: f32,
    /// Buzz's voice channel: one voice line at a time (0x49EA60 / 0x4A3E60).
    voice: Option<Voice>,
    /// The buffers per sample slot: a free one plays; with all six busy, the one furthest
    /// through (started first) restarts. Each with the order it was started in.
    buffers: HashMap<u16, Vec<(Voice, u64)>>,
    /// Owned sounds (0x4A3980): one looping buffer per (slot, owner), stopped 16 ticks after
    /// its owner last played it (0x4A3BE0).
    owned: HashMap<(u16, u32), (Voice, i32)>,
    /// Buffers started so far, to order them.
    started: u64,
}

impl<B: AudioBackend> Sound<B> {
    pub fn new(backend: B, bank: SoundBank) -> Sound<B> {
        Sound { backend, bank, sfx: 1.0, voice: None, buffers: HashMap::new(), owned: HashMap::new(), started: 0 }
    }

    /// Sound `id` at `rel` from the listener (game space), heard along `right` and `forward`;
    /// on the voice channel if `voice`, and as `owner`'s if the sound is an owned one.
    pub fn play(&mut self, id: u16, voice: bool, owner: u32, rel: Vec3, right: Vec3, forward: Vec3) {
        if voice && self.voice.is_some_and(|v| self.backend.playing(v)) {
            return;
        }
        let Some((_, vol, _)) = self.bank.sound(id) else { return };
        let Some(slot) = self.bank.sound_slot(id) else { return };
        let (l, r) = positional(vol, rel, right, forward);
        let gains = self.gains(l, r);
        if self.bank.is_owned(id) {
            // Played again: kept going, its balance following the owner (0x4A3980).
            self.owned_loop(slot, owner, gains, true);
            return;
        }
        if voice {
            let Some(sample) = self.bank.slot(slot) else { return };
            let new = emit(&mut self.backend, sample, gains);
            if let Some(old) = std::mem::replace(&mut self.voice, new) {
                self.backend.stop(old);
            }
        } else {
            self.buffered(slot, gains);
        }
    }

    /// An owned sound played with obj 0 (0x49E660 → 0x4A3980 at the table's two volumes):
    /// one loop per owner, kept going while played again each tick.
    pub fn play_owned_flat(&mut self, id: u16, owner: u32) {
        let Some((_, l, r)) = self.bank.sound(id) else { return };
        let Some(slot) = self.bank.sound_slot(id) else { return };
        let gains = self.gains(l, r);
        if !self.bank.is_owned(id) {
            self.buffered(slot, gains);
            return;
        }
        self.owned_loop(slot, owner, gains, false);
    }

    /// A sound with no position (PlaySound with obj 0: 0x4A37E0), at its two table volumes.
    pub fn play_flat(&mut self, id: u16) {
        let Some((_, l, r)) = self.bank.sound(id) else { return };
        let Some(slot) = self.bank.sound_slot(id) else { return };
        let gains = self.gains(l, r);
        self.buffered(slot, gains);
    }

    /// A sample slot played at a position (0x4A3810), as jingle steps do.
    pub fn play_slot(&mut self, slot: u16, vol: i32, rel: Vec3, right: Vec3, forward: Vec3) {
        let (l, r) = positional(vol, rel, right, forward);
        let gains = self.gains(l, r);
        self.buffered(slot, gains);
    }

    /// 0x4A3BE0 for `ticks` ticks: owned sounds not played again stop.
    pub fn tick_owned(&mut self, ticks: i32) {
        let backend = &mut self.backend;
        self.owned.retain(|_, (v, t)| {
            *t -= ticks;
            if *t <= 0 {
                backend.stop(*v);
            }
            *t > 0
        });
    }

    /// The table's left and right volumes as gains, at the sound level.
    fn gains(&self, l: i32, r: i32) -> [f32; 2] {
        let (gl, gr) = self.bank.gains(l, r);
        [gl * self.sfx, gr * self.sfx]
    }

    /// `owner`'s loop of `slot`: kept going if it still is (with new gains if `follow`),
    /// otherwise started.
    fn owned_loop(&mut self, slot: u16, owner: u32, gains: [f32; 2], follow: bool) {
        let key = (slot, owner);
        if let Some((v, t)) = self.owned.get_mut(&key)
            && self.backend.playing(*v)
        {
            *t = OWNED_TICKS;
            if follow {
                self.backend.set_gains(*v, gains);
            }
            return;
        }
        let Some(sample) = self.bank.slot(slot) else { return };
        let Some(v) = self.backend.start(sample, gains, true) else { return };
        if let Some((old, _)) = self.owned.insert(key, (v, OWNED_TICKS)) {
            self.backend.stop(old);
        }
    }

    /// Plays `slot` on one of its six buffers, as 0x47DE50 picks them.
    fn buffered(&mut self, slot: u16, gains: [f32; 2]) {
        let Some(sample) = self.bank.slot(slot) else { return };
        let Some(v) = emit(&mut self.backend, sample, gains) else { return };
        self.started += 1;
        let backend = &mut self.backend;
        let bufs = self.buffers.entry(slot).or_default();
        bufs.retain(|(b, _)| backend.playing(*b));
        if bufs.len() >= BUFFERS_PER_SAMPLE
            && let Some(k) = (0..bufs.len()).min_by_key(|&k| bufs[k].1)
        {
            backend.stop(bufs.swap_remove(k).0);
        }
        bufs.push((v, self.started));
    }
}

/// `sample` played once at `gains`; nothing if it would be silent.
fn emit<B: AudioBackend>(backend: &mut B, sample: &Sample, gains: [f32; 2]) -> Option<Voice> {
    if gains[0].max(gains[1]) < 1e-3 {
        return None;
    }
    backend.start(sample, gains, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A backend that only keeps count: voices sound until stopped or `finish`ed.
    #[derive(Default)]
    struct Fake {
        next: Voice,
        live: HashMap<Voice, (u16, [f32; 2], bool)>,
        stopped: Vec<Voice>,
    }

    impl Fake {
        fn finish(&mut self, v: Voice) {
            self.live.remove(&v);
        }
    }

    impl AudioBackend for Fake {
        fn start(&mut self, sample: &Sample, gains: [f32; 2], looped: bool) -> Option<Voice> {
            self.next += 1;
            self.live.insert(self.next, (sample.data.len() as u16, gains, looped));
            Some(self.next)
        }
        fn set_gains(&mut self, voice: Voice, gains: [f32; 2]) {
            if let Some(l) = self.live.get_mut(&voice) {
                l.1 = gains;
            }
        }
        fn stop(&mut self, voice: Voice) {
            self.live.remove(&voice);
            self.stopped.push(voice);
        }
        fn playing(&self, voice: Voice) -> bool {
            self.live.contains_key(&voice)
        }
        fn start_music(&mut self, _: Pcm, _: f32) -> Result<(), String> {
            Ok(())
        }
        fn pause_music(&mut self) {}
        fn resume_music(&mut self) {}
        fn music_volume(&self) -> Option<f32> {
            None
        }
        fn set_music_volume(&mut self, _: f32) {}
    }

    fn sound() -> Sound<Fake> {
        Sound::new(Fake::default(), SoundBank::with_slots(vec![Sample { rate: 11025, data: vec![1000; 64] }]))
    }

    #[test]
    fn a_seventh_buffer_restarts_the_oldest_of_six() {
        let mut s = sound();
        for _ in 0..BUFFERS_PER_SAMPLE {
            s.play_slot(0, 0x7F, Vec3::ZERO, Vec3::X, Vec3::Z);
        }
        assert_eq!(s.backend.live.len(), BUFFERS_PER_SAMPLE);
        assert!(s.backend.stopped.is_empty());
        s.play_slot(0, 0x7F, Vec3::ZERO, Vec3::X, Vec3::Z);
        assert_eq!(s.backend.stopped, vec![1], "the first started is the one restarted");
        assert_eq!(s.backend.live.len(), BUFFERS_PER_SAMPLE);
    }

    #[test]
    fn finished_buffers_free_their_place() {
        let mut s = sound();
        for _ in 0..BUFFERS_PER_SAMPLE {
            s.play_slot(0, 0x7F, Vec3::ZERO, Vec3::X, Vec3::Z);
        }
        s.backend.finish(3);
        s.play_slot(0, 0x7F, Vec3::ZERO, Vec3::X, Vec3::Z);
        assert!(s.backend.stopped.is_empty(), "a free buffer plays; none is cut");
    }

    #[test]
    fn silence_plays_nothing() {
        let mut s = sound();
        s.sfx = 0.0;
        s.play_slot(0, 0x7F, Vec3::ZERO, Vec3::X, Vec3::Z);
        assert!(s.backend.live.is_empty());
    }
}
