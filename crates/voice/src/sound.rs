//! Checks the sound itself, so a bad microphone is not mistaken for a bad speaker.
/// Numbers of sound in one second.
pub const RATE: usize = 16_000;
/// Which advice fits: the first is for Windows, and the second for the appliance.
const HERE: usize = if cfg!(windows) { 0 } else { 1 };

/// All in decibels. 0 is the loudest possible, -60 is a quiet room.
#[derive(Debug, Clone, Copy)]
pub struct Sound {
    peak: f32,
    /// The loud parts.
    speech: f32,
    /// The quiet parts.
    noise: f32,
    /// How much of the sound hits the limit, from 0 to 1.
    cut: f32,
    seconds: f32,
}

fn db(x: f32) -> f32 {
    20.0 * x.max(1e-6).log10()
}

pub fn loudness(piece: &[f32]) -> f32 {
    db((piece.iter().map(|x| x * x).sum::<f32>() / piece.len().max(1) as f32).sqrt())
}

/// For the small bar in the window: -70 dB gives 0, -20 dB gives 1.
pub fn level(piece: &[f32]) -> f32 {
    ((loudness(piece) + 70.0) / 50.0).clamp(0.0, 1.0)
}

pub fn measure(all: &[f32]) -> Sound {
    let mut parts: Vec<f32> = all.chunks(RATE / 50).map(loudness).collect();
    parts.sort_by(f32::total_cmp);
    let part = |share: f32| parts.get((parts.len() as f32 * share) as usize).copied().unwrap_or(-120.0);
    Sound {
        peak: db(all.iter().fold(0.0, |m: f32, x| m.max(x.abs()))),
        speech: part(0.9),
        noise: part(0.1),
        cut: all.iter().filter(|x| x.abs() > 0.99).count() as f32 / all.len().max(1) as f32,
        seconds: all.len() as f32 / RATE as f32,
    }
}

/// Makes a quiet voice louder for the ears, as much as its loudest moment so far allows. It never
/// goes up again, so the pauses do not become loud.
pub struct Boost {
    peak: f32,
}

impl Default for Boost {
    fn default() -> Boost {
        Boost { peak: 0.25 / 8.0 } // at most 8 times louder: more did not help in tests
    }
}

impl Boost {
    pub fn apply(&mut self, piece: &[f32]) -> Vec<f32> {
        self.peak = piece.iter().fold(self.peak, |m, x| m.max(x.abs()));
        let gain = (0.25 / self.peak).max(1.0);
        piece.iter().map(|x| x * gain).collect()
    }
}

impl Sound {
    /// Between the voice and the room. `None`: they are too close.
    #[cfg(any(target_os = "linux", test))]
    pub fn middle(&self) -> Option<f32> {
        (self.speech - self.noise > 10.0).then_some((self.speech + self.noise) / 2.0)
    }

    /// `heard` says whether any words came out.
    pub fn advice(&self, heard: bool) -> Option<&'static str> {
        if self.seconds < 0.4 {
            return Some("That was too short. Hold the button while you talk.");
        }
        if self.peak < -75.0 {
            return Some(["The microphone gives no sound at all. It may be muted or switched off. Look in Windows Settings > System > Sound.", "The microphone gives no sound at all. It may be muted or switched off."][HERE]);
        }
        if self.cut > 0.002 {
            return Some(["The sound is too loud and breaks up. Move back a little, or turn the microphone down in Windows Settings > System > Sound.", "The sound is too loud and breaks up. Move back a little."][HERE]);
        }
        let above = self.speech - self.noise;
        match heard {
            false if above < 10.0 => Some("I heard no voice, only the room. Hold the button while you talk."),
            false if self.speech < -50.0 => Some(["I heard something, but it was too quiet. Come closer, or turn the microphone up in Windows Settings > System > Sound.", "I heard something, but it was too quiet. Come closer."][HERE]),
            false => Some("I did not hear any words. Please try again."),
            true if above < 10.0 => Some("It is noisy around you, so please check the words."),
            true if self.speech < -58.0 => Some("Your voice was very quiet, so please check the words. It helps to come closer."),
            true => None,
        }
    }
}
