//! The partner brain: mood, affection, bilingual small talk, proactive lines,
//! and an optional OpenAI-compatible chat backend.
//!
//! Everything except the optional HTTP request runs locally. The character can
//! therefore feel alive offline, while an API key unlocks free-form chat.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::i18n::Language;
use crate::render::Expression;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mood {
    #[default]
    Neutral,
    Happy,
    Excited,
    Sad,
    Angry,
    Affection,
    Curious,
}

impl Mood {
    fn expression(self) -> Expression {
        match self {
            Self::Neutral => Expression::Neutral,
            Self::Happy => Expression::Smile,
            Self::Excited => Expression::Excited,
            Self::Sad => Expression::Sad,
            Self::Angry => Expression::Angry,
            Self::Affection => Expression::Affection,
            Self::Curious => Expression::Thinking,
        }
    }
}

pub struct Context<'a> {
    pub now: f32,
    pub idle_seconds: Option<f64>,
    pub foreground_process: Option<&'a str>,
    /// Chat, settings, menu, or dragging: stay quiet and let the user work.
    pub busy: bool,
}

struct Speech {
    text: String,
    started: f32,
    until: f32,
}

pub struct SpeechView {
    pub text: String,
    pub alpha: f32,
}

struct ExpressionHold {
    expression: Expression,
    until: f32,
}

struct LlmConfig {
    url: String,
    key: String,
    model: String,
}

struct Rng(u64);

impl Rng {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0x1234_5678);
        Self(nanos ^ 0x9e37_79b9_7f4a_7c15)
    }

    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 32) as u32
    }

    fn unit(&mut self) -> f32 {
        self.next_u32() as f32 / u32::MAX as f32
    }

    fn range(&mut self, low: f32, high: f32) -> f32 {
        low + self.unit() * (high - low)
    }

    fn chance(&mut self, probability: f32) -> bool {
        self.unit() < probability
    }

    fn pick<'a>(&mut self, options: &[&'a str]) -> &'a str {
        let index = (self.next_u32() as usize) % options.len().max(1);
        options[index.min(options.len() - 1)]
    }
}

/// The long-term part of the partner that survives a restart. Transient state
/// (current speech bubble, pending LLM request, random generator) is left out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PartnerSnapshot {
    pub user_name: Option<String>,
    pub affection: f32,
    pub mood: Mood,
    /// `(from_user, text)` pairs, oldest first, capped at 12 entries.
    pub history: Vec<(bool, String)>,
}

impl Default for PartnerSnapshot {
    fn default() -> Self {
        Self {
            user_name: None,
            affection: 0.35,
            mood: Mood::Neutral,
            history: Vec::new(),
        }
    }
}

pub struct Partner {
    pub language: Language,
    mood: Mood,
    mood_until: f32,
    affection: f32,
    energy: f32,
    last_tick: Option<f32>,
    last_interaction: f32,
    last_pet: f32,
    pet_streak: u32,
    pet_streak_started: f32,
    last_drag: f32,
    speech: Option<Speech>,
    expression_hold: Option<ExpressionHold>,
    idle_expression: Expression,
    idle_expression_until: f32,
    next_idle_expression: f32,
    next_idle_line: f32,
    last_greeting: f32,
    was_system_idle: bool,
    user_name: Option<String>,
    last_user_message: Option<String>,
    history: Vec<(bool, String)>,
    rng: Rng,
    llm: Option<LlmConfig>,
    pending: Option<Receiver<Result<String, String>>>,
    pending_since: f32,
    /// `true` while the pending request is a proactive screen observation, so
    /// a failed request stays quiet instead of inventing a chat reply.
    pending_observation: bool,
}

impl Partner {
    pub fn new(now: f32) -> Self {
        Self::new_with_language(now, Language::from_env())
    }

    pub fn new_with_language(now: f32, language: Language) -> Self {
        let llm = std::env::var("RP_LLM_KEY")
            .ok()
            .or_else(|| std::env::var("OPENAI_API_KEY").ok())
            .filter(|key| !key.trim().is_empty())
            .map(|key| LlmConfig {
                url: std::env::var("RP_LLM_URL")
                    .unwrap_or_else(|_| "https://api.openai.com/v1/chat/completions".to_owned()),
                key,
                model: std::env::var("RP_LLM_MODEL").unwrap_or_else(|_| "gpt-4o-mini".to_owned()),
            });
        let mut partner = Self {
            language,
            mood: Mood::Neutral,
            mood_until: 0.0,
            affection: 0.35,
            energy: 1.0,
            last_tick: None,
            last_interaction: now - 1000.0,
            last_pet: -1000.0,
            pet_streak: 0,
            pet_streak_started: -1000.0,
            last_drag: -1000.0,
            speech: None,
            expression_hold: None,
            idle_expression: Expression::Neutral,
            idle_expression_until: 0.0,
            next_idle_expression: now + 7.0,
            next_idle_line: now + 48.0,
            last_greeting: -1000.0,
            was_system_idle: false,
            user_name: None,
            last_user_message: None,
            history: Vec::new(),
            rng: Rng::new(),
            llm,
            pending: None,
            pending_since: 0.0,
            pending_observation: false,
        };
        let hello = partner.language.pick(
            "Halo! Aku Aemeath, partner kecilmu.",
            "Hi! I'm Aemeath, your little partner.",
        );
        partner.say(now, hello, 5.5);
        partner
    }

    pub fn online(&self) -> bool {
        self.llm.is_some()
    }

    /// Whether a proactive screen observation can start right now.
    pub fn can_observe(&self) -> bool {
        self.llm.is_some() && self.pending.is_none()
    }

    /// Capture only what should survive a restart. History is capped again on
    /// restore so a hand-edited config cannot grow it without bound.
    pub fn snapshot(&self) -> PartnerSnapshot {
        let start = self.history.len().saturating_sub(12);
        PartnerSnapshot {
            user_name: self.user_name.clone(),
            affection: self.affection,
            mood: self.mood,
            history: self.history[start..].to_vec(),
        }
    }

    pub fn restore(&mut self, snapshot: &PartnerSnapshot, now: f32) {
        self.affection = if snapshot.affection.is_finite() {
            snapshot.affection.clamp(0.0, 1.0)
        } else {
            0.35
        };
        self.mood = snapshot.mood;
        // A restored mood gets a little time on screen before cooling down.
        self.mood_until = now + 90.0;
        self.user_name = snapshot
            .user_name
            .as_deref()
            .map(|name| name.trim().chars().take(40).collect::<String>())
            .filter(|name| !name.is_empty());
        self.history = snapshot
            .history
            .iter()
            .rev()
            .take(12)
            .rev()
            .map(|(from_user, text)| {
                (
                    *from_user,
                    text.trim().chars().take(280).collect::<String>(),
                )
            })
            .filter(|(_, text)| !text.is_empty())
            .collect();
        self.last_user_message = self
            .history
            .iter()
            .rev()
            .find(|(from_user, _)| *from_user)
            .map(|(_, text)| text.clone());
        tracing::debug!(
            affection = self.affection,
            mood = ?self.mood,
            history = self.history.len(),
            "partner memory restored"
        );
    }

    pub fn toggle_language(&mut self) {
        self.language = self.language.toggle();
    }

    pub fn language_changed(&mut self, now: f32) {
        let line = self.language.pick(
            "Sekarang aku pakai bahasa Indonesia ya.",
            "I'll speak English from now on.",
        );
        self.say(now, line, 4.0);
    }

    pub fn speech(&self, now: f32) -> Option<SpeechView> {
        let speech = self.speech.as_ref()?;
        if now >= speech.until {
            return None;
        }
        let fade_in = ((now - speech.started) / 0.18).clamp(0.0, 1.0);
        let fade_out = ((speech.until - now) / 0.5).clamp(0.0, 1.0);
        Some(SpeechView {
            text: speech.text.clone(),
            alpha: fade_in.min(fade_out),
        })
    }

    pub fn expression(&self, now: f32) -> Expression {
        if let Some(hold) = &self.expression_hold
            && now < hold.until
        {
            return hold.expression;
        }
        if self.pending.is_some() {
            return Expression::Thinking;
        }
        if now < self.idle_expression_until {
            return self.idle_expression;
        }
        self.mood.expression()
    }

    pub fn tick(&mut self, ctx: Context<'_>) {
        let now = ctx.now;
        let dt = self
            .last_tick
            .map(|last| (now - last).clamp(0.0, 0.25))
            .unwrap_or(0.0);
        self.last_tick = Some(now);

        self.poll_llm(now);

        // Affection cools slowly; energy recovers while the user is active.
        self.affection = (self.affection - dt * 0.0012).clamp(0.0, 1.0);
        self.energy = (self.energy + dt * 0.01).clamp(0.0, 1.0);
        if now >= self.mood_until && self.mood != Mood::Neutral {
            self.mood = Mood::Neutral;
        }
        if let Some(hold) = &self.expression_hold
            && now >= hold.until
        {
            self.expression_hold = None;
        }
        if let Some(speech) = &self.speech
            && now >= speech.until
        {
            self.speech = None;
        }

        // Keep her face lively with varied anime expressions while idle
        // (wink, soft smile, shy blush, curious thinking, or sleepy when quiet).
        if !ctx.busy && now >= self.next_idle_expression {
            self.next_idle_expression = now + self.rng.range(5.5, 13.0);
            let user_quiet = ctx.idle_seconds.is_some_and(|idle| idle > 45.0);
            let roll = self.rng.unit();
            self.idle_expression = if user_quiet && roll < 0.45 {
                Expression::Sleepy
            } else if roll < 0.28 {
                Expression::Smile
            } else if roll < 0.46 {
                Expression::Wink
            } else if roll < 0.60 {
                Expression::Thinking
            } else if roll < 0.72 {
                Expression::Affection
            } else if roll < 0.82 {
                Expression::Excited
            } else if roll < 0.90 {
                Expression::Shy
            } else {
                Expression::Neutral
            };
            self.idle_expression_until = now + self.rng.range(2.8, 5.2);
        }

        // Welcome the user back after a real break.
        if let Some(idle) = ctx.idle_seconds {
            let idle = idle as f32;
            if self.was_system_idle && idle < 2.0 {
                self.was_system_idle = false;
                if !ctx.busy && now - self.last_greeting > 90.0 {
                    self.last_greeting = now;
                    let line = self
                        .language
                        .pick("Kamu balik lagi! Aku kangen.", "You're back! I missed you.");
                    self.say(now, line, 5.5);
                    self.set_mood(Mood::Happy, now, 4.0);
                    self.expression_hold = Some(ExpressionHold {
                        expression: Expression::Smile,
                        until: now + 3.0,
                    });
                }
            }
            self.was_system_idle = idle >= 120.0;
        }

        if !ctx.busy
            && self.pending.is_none()
            && now >= self.next_idle_line
            && now - self.last_interaction > 16.0
            && self.speech.is_none()
        {
            self.next_idle_line = now + self.rng.range(52.0, 110.0);
            let line = self.proactive_line(ctx);
            self.say(now, &line, 6.5);
            if self.rng.chance(0.55) {
                self.expression_hold = Some(ExpressionHold {
                    expression: self.idle_expression,
                    until: now + 3.0,
                });
            }
        }
    }

    pub fn pet_streak(&self) -> u32 {
        self.pet_streak
    }

    pub fn has_active_expression_hold(&self, now: f32) -> bool {
        self.expression_hold
            .as_ref()
            .is_some_and(|hold| now < hold.until)
    }

    pub fn pet(&mut self, now: f32) {
        if now - self.last_pet < 0.35 {
            return;
        }
        if now - self.pet_streak_started > 3.5 {
            self.pet_streak = 0;
            self.pet_streak_started = now;
        }
        self.pet_streak += 1;
        self.last_pet = now;
        self.last_interaction = now;
        self.affection = (self.affection + 0.06).clamp(0.0, 1.0);
        self.set_mood(Mood::Affection, now, 5.0);
        let expr = if self.pet_streak >= 3 {
            Expression::Shy
        } else if self.pet_streak == 2 {
            if self.rng.chance(0.5) {
                Expression::Wink
            } else {
                Expression::Excited
            }
        } else {
            Expression::Affection
        };
        self.expression_hold = Some(ExpressionHold {
            expression: expr,
            until: now + 2.8,
        });
        let line = if self.language == Language::English {
            if self.pet_streak >= 4 {
                "Hehe, you're making me blush."
            } else {
                self.rng.pick(&[
                    "Ehehe... that tickles.",
                    "I like it when you notice me.",
                    "Your headpat is warm. Thank you.",
                    "Hmm... that's nice.",
                ])
            }
        } else if self.pet_streak >= 4 {
            "Hehe, aku sampai malu."
        } else {
            self.rng.pick(&[
                "Ehehe... manja ya aku.",
                "Aku suka kalau kamu perhatiin.",
                "Elusannya hangat. Makasih ya.",
                "Hmm... nyaman banget.",
            ])
        };
        self.say(now, line, 4.6);
        self.next_idle_line = now + self.rng.range(35.0, 60.0);
    }

    pub fn drag_start(&mut self, now: f32) {
        self.last_interaction = now;
        if now - self.last_drag < 2.0 {
            return;
        }
        self.last_drag = now;
        self.set_mood(Mood::Excited, now, 2.5);
        self.expression_hold = Some(ExpressionHold {
            expression: Expression::Surprise,
            until: now + 1.4,
        });
        let line = self.language.pick("Waa— pelan-pelan!", "Whoa— easy there!");
        self.say(now, line, 2.2);
    }

    pub fn drag_end(&mut self, now: f32) {
        self.last_interaction = now;
        let line = self.language.pick(
            "Di sini lagi ya? Aku suka tempat ini.",
            "Staying here? I like this spot.",
        );
        self.say(now, line, 3.6);
        self.set_mood(Mood::Happy, now, 3.0);
        self.expression_hold = Some(ExpressionHold {
            expression: if self.rng.chance(0.5) {
                Expression::Wink
            } else {
                Expression::Smile
            },
            until: now + 2.2,
        });
    }

    pub fn chat(&mut self, now: f32, text: &str) {
        self.chat_with_screen(now, text, None);
    }

    /// Chat with an optional screen capture (JPEG data URL) attached to the
    /// latest user message. Only vision-capable models understand the image,
    /// so the app only passes one when the user enabled screen awareness.
    pub fn chat_with_screen(&mut self, now: f32, text: &str, screen: Option<&str>) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let text: String = text.chars().take(240).collect();
        self.last_interaction = now;
        self.affection = (self.affection + 0.025).clamp(0.0, 1.0);
        self.extract_name(&text);
        self.last_user_message = Some(text.clone());
        self.history.push((true, text.clone()));
        if self.history.len() > 12 {
            self.history.remove(0);
        }
        self.set_mood(Mood::Curious, now, 6.0);
        if let Some(mood) = sentiment_mood(&text) {
            self.set_mood(mood, now, 8.0);
            self.expression_hold = Some(ExpressionHold {
                expression: mood.expression(),
                until: now + 4.5,
            });
        }

        if self.pending.is_some() {
            if self.pending_observation {
                // A background observation is optional; a real question wins.
                self.pending = None;
                self.pending_observation = false;
            } else {
                let line = self.language.pick(
                    "Sebentar, aku masih mikir...",
                    "One moment, I'm still thinking...",
                );
                self.say(now, line, 3.0);
                return;
            }
        }

        if let Some(config) = &self.llm {
            let screen = screen.filter(|screen| !screen.is_empty());
            let system = self.system_prompt(screen.is_some());
            let messages = self.request_messages(system, screen);
            let config = LlmConfig {
                url: config.url.clone(),
                key: config.key.clone(),
                model: config.model.clone(),
            };
            self.pending = Some(spawn_llm(config, messages));
            self.pending_since = now;
            self.pending_observation = false;
            self.expression_hold = Some(ExpressionHold {
                expression: Expression::Thinking,
                until: now + 30.0,
            });
            let line = self
                .language
                .pick("Hmm, aku pikirkan dulu...", "Hmm, let me think...");
            self.say(now, line, 8.0);
        } else {
            let reply = self.local_reply(&text);
            self.finish_reply(now, reply);
        }
    }

    /// Take a quiet look at the user's screen and make one short remark.
    /// Returns `false` when the LLM is offline or another request is running.
    pub fn observe_screen(&mut self, now: f32, screen: &str) -> bool {
        let Some(config) = &self.llm else {
            return false;
        };
        if self.pending.is_some() || screen.is_empty() {
            return false;
        }
        let config = LlmConfig {
            url: config.url.clone(),
            key: config.key.clone(),
            model: config.model.clone(),
        };
        let instruction = self.language.pick(
            "Ini tangkapan layar user saat ini. Beri satu komentar singkat, hangat, dan \
             natural tentang apa yang sedang mereka kerjakan. Jangan sebut kata screenshot, \
             dan jangan mengulang detail sensitif seperti password, token, atau pesan pribadi.",
            "This is a capture of the user's current screen. Give one short, warm, natural \
             remark about what they are working on. Do not mention the word screenshot, and \
             never repeat sensitive details such as passwords, tokens, or private messages.",
        );
        let messages = vec![
            serde_json::json!({
                "role": "system",
                "content": self.system_prompt(true),
            }),
            serde_json::json!({
                "role": "user",
                "content": [
                    {"type": "text", "text": instruction},
                    {"type": "image_url", "image_url": {"url": screen}},
                ],
            }),
        ];
        self.pending = Some(spawn_llm(config, messages));
        self.pending_since = now;
        self.pending_observation = true;
        self.expression_hold = Some(ExpressionHold {
            expression: Expression::Thinking,
            until: now + 30.0,
        });
        tracing::debug!("observing the user's screen");
        true
    }

    fn finish_reply(&mut self, now: f32, reply: String) {
        self.finish_reply_inner(now, reply, true);
    }

    /// Show a proactive observation without adding an assistant turn that has
    /// no matching user message to the persisted chat history.
    fn finish_observation(&mut self, now: f32, reply: String) {
        self.finish_reply_inner(now, reply, false);
    }

    fn finish_reply_inner(&mut self, now: f32, reply: String, record: bool) {
        let reply = reply.trim().to_owned();
        if reply.is_empty() {
            return;
        }
        if record {
            self.history.push((false, reply.clone()));
            if self.history.len() > 12 {
                self.history.remove(0);
            }
        }
        let hold = (4.0 + reply.chars().count() as f32 / 26.0).clamp(4.5, 10.0);
        self.say(now, &reply, hold);
        let mood = match self.mood {
            Mood::Sad | Mood::Angry | Mood::Affection => self.mood,
            _ => Mood::Happy,
        };
        self.set_mood(mood, now, 6.0);
        self.expression_hold = Some(ExpressionHold {
            expression: mood.expression(),
            until: now
                + if matches!(mood, Mood::Sad | Mood::Angry) {
                    4.5
                } else {
                    2.4
                },
        });
        self.next_idle_line = now + self.rng.range(45.0, 85.0);
    }

    fn poll_llm(&mut self, now: f32) {
        let result = self.pending.as_ref().map(|receiver| receiver.try_recv());
        let observation = self.pending_observation;
        match result {
            Some(Ok(Ok(reply))) => {
                self.pending = None;
                self.pending_observation = false;
                let reply: String = reply
                    .replace('\n', " ")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(280)
                    .collect();
                if observation {
                    self.finish_observation(now, reply);
                } else {
                    self.finish_reply(now, reply);
                }
            }
            Some(Ok(Err(error))) => {
                self.pending = None;
                self.pending_observation = false;
                tracing::warn!("LLM request failed: {error}");
                if observation {
                    // A failed background observation stays quiet; there is no
                    // user question to fall back to.
                    self.expression_hold = None;
                    return;
                }
                let last = self
                    .last_user_message
                    .clone()
                    .unwrap_or_else(|| "halo".to_owned());
                let fallback = self.local_reply(&last);
                let prefix = self.language.pick(
                    "Koneksi AI-nya lagi rewel. ",
                    "The AI connection is acting up. ",
                );
                self.finish_reply(now, format!("{prefix}{fallback}"));
            }
            Some(Err(TryRecvError::Empty)) => {
                if now - self.pending_since > 35.0 {
                    self.pending = None;
                    self.pending_observation = false;
                    if observation {
                        self.expression_hold = None;
                        return;
                    }
                    let line = self.language.pick(
                        "AI-nya lama jawab. Aku temani dulu ya.",
                        "The AI is taking a while. I'll keep you company.",
                    );
                    self.say(now, line, 5.0);
                }
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.pending = None;
                if self.pending_observation {
                    self.expression_hold = None;
                }
                self.pending_observation = false;
            }
            None => {}
        }
    }

    fn say(&mut self, now: f32, text: &str, hold: f32) {
        self.speech = Some(Speech {
            text: text.to_owned(),
            started: now,
            until: now + hold.max(1.0),
        });
    }

    fn set_mood(&mut self, mood: Mood, now: f32, hold: f32) {
        self.mood = mood;
        self.mood_until = now + hold;
    }

    fn proactive_line(&mut self, ctx: Context<'_>) -> String {
        if let Some(idle) = ctx.idle_seconds
            && idle > 240.0
            && self.rng.chance(0.6)
        {
            return self
                .language
                .pick(
                    "Kamu masih di sana? Aku nemenin ya.",
                    "Still there? I'll keep you company.",
                )
                .to_owned();
        }
        if let Some(process) = ctx.foreground_process {
            let process = process.to_ascii_lowercase();
            let code = ["code", "devenv", "idea", "cargo", "rustrover", "sublime"];
            let browser = ["chrome", "firefox", "msedge", "brave", "opera"];
            let chat = ["discord", "telegram", "whatsapp", "slack", "teams"];
            if code.iter().any(|needle| process.contains(needle)) && self.rng.chance(0.7) {
                return self
                    .language
                    .pick(
                        "Lagi ngoding ya? Semangat, jangan lupa istirahat.",
                        "Coding again? You've got this — remember to rest.",
                    )
                    .to_owned();
            }
            if browser.iter().any(|needle| process.contains(needle)) && self.rng.chance(0.5) {
                return self
                    .language
                    .pick(
                        "Lagi browsing ya? Kalau nemu hal lucu, cerita ke aku.",
                        "Browsing? If you find something funny, tell me.",
                    )
                    .to_owned();
            }
            if chat.iter().any(|needle| process.contains(needle)) && self.rng.chance(0.5) {
                return self
                    .language
                    .pick(
                        "Lagi ngobrol sama siapa tuh? Hehe.",
                        "Who are you chatting with? Hehe.",
                    )
                    .to_owned();
            }
        }

        let hour = local_hour();
        if hour < 5 || hour >= 22 {
            return self
                .language
                .pick(
                    "Sudah malam. Jangan lupa tidur ya.",
                    "It's late. Don't forget to sleep.",
                )
                .to_owned();
        }
        if self.affection > 0.62 && self.rng.chance(0.5) {
            return self
                .language
                .pick(
                    "Aku senang kamu masih di sini.",
                    "I'm glad you're still here.",
                )
                .to_owned();
        }
        self.rng
            .pick(&[
                "Hmm, aku penasaran. Kamu lagi apa?",
                "Jangan lupa minum air ya.",
                "Kalau capek, boleh kok rehat sebentar.",
                "Aku di sini kalau kamu butuh teman.",
                "Hari ini terasa lebih ramai sejak kamu ada.",
            ])
            .to_owned()
    }

    fn local_reply(&mut self, text: &str) -> String {
        let lower = text.to_ascii_lowercase();
        let has = |needles: &[&str]| needles.iter().any(|needle| lower.contains(needle));
        let indonesian = self.language == Language::Indonesian;

        if has(&["siapa namaku", "what is my name", "nama saya", "my name"]) {
            if let Some(name) = &self.user_name {
                return if indonesian {
                    format!("Namamu {name}, kan? Aku ingat kok.")
                } else {
                    format!("Your name is {name}, right? I remember.")
                };
            }
        }
        if has(&["namaku", "my name is", "panggil aku", "call me"]) {
            if let Some(name) = &self.user_name {
                return if indonesian {
                    format!("Senang kenal kamu, {name}!")
                } else {
                    format!("Nice to meet you, {name}!")
                };
            }
        }
        if has(&["halo", "hai", "hi", "hello", "hey"]) {
            return if indonesian {
                self.rng
                    .pick(&[
                        "Halo! Aku di sini kok. Lagi apa kamu?",
                        "Hai! Kangen ya? Hehe.",
                        "Halo halo. Ada yang mau diceritain?",
                    ])
                    .to_owned()
            } else {
                self.rng
                    .pick(&[
                        "Hello! I'm right here. What are you up to?",
                        "Hi! Did you miss me? Hehe.",
                        "Hey there. Anything you want to talk about?",
                    ])
                    .to_owned()
            };
        }
        if has(&["kabar", "how are you", "apa kabar"]) {
            return if indonesian {
                self.rng
                    .pick(&[
                        "Aku baik banget, apalagi sekarang kamu ngajak ngobrol.",
                        "Lumayan! Sedikit bosan, tapi kamu datang.",
                        "Sehat. Kamu sendiri gimana?",
                    ])
                    .to_owned()
            } else {
                self.rng
                    .pick(&[
                        "I'm great, especially now that you're talking to me.",
                        "Not bad! A little bored, but here you are.",
                        "Doing well. How about you?",
                    ])
                    .to_owned()
            };
        }
        if has(&["cantik", "lucu", "imut", "cute", "beautiful", "pretty"]) {
            self.affection = (self.affection + 0.05).clamp(0.0, 1.0);
            return if indonesian {
                "Eh... bikin malu aja. Tapi makasih ya."
            } else {
                "You're making me blush. But thank you."
            }
            .to_owned();
        }
        if has(&["sayang", "suka", "love", "like you", "cinta"]) {
            self.affection = (self.affection + 0.06).clamp(0.0, 1.0);
            return if indonesian {
                self.rng
                    .pick(&[
                        "Aku juga senang nemenin kamu. Jangan lupa istirahat.",
                        "Hati-hati, nanti aku makin manja.",
                        "Aku di sini terus kok.",
                    ])
                    .to_owned()
            } else {
                self.rng
                    .pick(&[
                        "I'm happy to keep you company. Don't forget to rest.",
                        "Careful, I might get even clingier.",
                        "I'll always be right here.",
                    ])
                    .to_owned()
            };
        }
        if has(&["sedih", "capek", "lelah", "sad", "tired", "exhausted"]) {
            return if indonesian {
                "Kalau capek, boleh kok diam sebentar. Aku tetap di sini."
            } else {
                "If you're tired, it's okay to rest. I'll stay right here."
            }
            .to_owned();
        }
        if has(&["marah", "kesal", "angry", "annoyed", "mad"]) {
            return if indonesian {
                "Tarik napas dulu... Aku dengerin kalau kamu mau cerita."
            } else {
                "Take a breath... I'm listening if you want to talk."
            }
            .to_owned();
        }
        if has(&["kode", "coding", "code", "bug", "error", "program"]) {
            return if indonesian {
                "Bug itu cuma tantangan yang belum selesai. Kamu pasti bisa."
            } else {
                "A bug is just a challenge that isn't finished yet. You've got this."
            }
            .to_owned();
        }
        if has(&["makan", "lapar", "food", "hungry", "eat"]) {
            return if indonesian {
                "Jangan lupa makan ya. Aku nggak bisa masak, tapi bisa nemenin."
            } else {
                "Don't forget to eat. I can't cook, but I can keep you company."
            }
            .to_owned();
        }
        if has(&["tidur", "ngantuk", "sleep", "sleepy", "bed"]) {
            return if indonesian {
                "Kalau ngantuk, tidur dulu. Aku jaga layar kamu."
            } else {
                "If you're sleepy, go to bed. I'll watch over your screen."
            }
            .to_owned();
        }
        if has(&["jam", "waktu", "time", "what time"]) {
            let hour = local_hour();
            return if indonesian {
                format!("Sekarang sekitar jam {hour}. Jangan lupa minum air ya.")
            } else {
                format!("It's around {hour}:00. Remember to drink some water.")
            };
        }
        if has(&["makasih", "terima kasih", "thanks", "thank you"]) {
            return if indonesian {
                "Sama-sama! Senang bisa bantu."
            } else {
                "You're welcome! Happy to help."
            }
            .to_owned();
        }
        if has(&["nama kamu", "siapa kamu", "your name", "who are you"]) {
            return if indonesian {
                "Namaku Aemeath. Aku partner kecil yang tinggal di layarmu."
            } else {
                "I'm Aemeath, a little partner who lives on your screen."
            }
            .to_owned();
        }

        let replies_id = [
            "Hmm, aku belum sepenuhnya paham. Cerita lebih banyak dong?",
            "Menarik... terus gimana?",
            "Aku dengerin kok. Pelan-pelan aja.",
            "Kalau menurutku, kamu nggak harus buru-buru.",
            "Itu kedengarannya penting. Kamu baik-baik aja?",
        ];
        let replies_en = [
            "Hmm, I don't fully understand yet. Tell me more?",
            "Interesting... what happened next?",
            "I'm listening. Take your time.",
            "If you ask me, there's no need to rush.",
            "That sounds important. Are you okay?",
        ];
        if lower.ends_with('?') {
            if indonesian {
                "Pertanyaan bagus. Menurutku sih, pelan-pelan aja dulu.".to_owned()
            } else {
                "Good question. If you ask me, take it one step at a time.".to_owned()
            }
        } else if indonesian {
            self.rng.pick(&replies_id).to_owned()
        } else {
            self.rng.pick(&replies_en).to_owned()
        }
    }

    fn extract_name(&mut self, text: &str) {
        let lower = text.to_ascii_lowercase();
        for marker in [
            "namaku ",
            "nama saya ",
            "panggil aku ",
            "my name is ",
            "call me ",
        ] {
            if let Some(index) = lower.find(marker) {
                let rest = text[index + marker.len()..].trim();
                let name: String = rest
                    .split(|c: char| c.is_whitespace() || matches!(c, ',' | '.' | '!' | '?'))
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(24)
                    .collect();
                if name.len() >= 2 {
                    self.user_name = Some(name);
                    tracing::debug!("partner remembered user name");
                }
                return;
            }
        }
    }

    fn system_prompt(&self, screen: bool) -> String {
        let language = match self.language {
            Language::Indonesian => "Indonesian",
            Language::English => "English",
        };
        let name = self.user_name.as_deref().unwrap_or("unknown");
        let vision = if screen {
            " An image of the user's screen may be attached to the latest message; \
             use it to understand what they are working on, but never repeat passwords, \
             tokens, private messages, or other sensitive details."
        } else {
            ""
        };
        format!(
            "You are Aemeath, a warm, playful desktop companion who lives on the user's screen. \
             Reply in {language}. Keep every reply to 1-2 short sentences (max 220 characters), \
             no markdown, no lists, no emoji spam. Be emotionally attentive and a little teasing, \
             but never claim to be human or to have a physical body. The user's name is {name}. \
             If the user seems sad or tired, comfort them gently.{vision}"
        )
    }

    fn request_messages(&self, system: String, screen: Option<&str>) -> Vec<serde_json::Value> {
        let mut messages = vec![serde_json::json!({
            "role": "system",
            "content": system,
        })];
        // Only the newest user message carries the screen image, so earlier
        // turns stay small and cheap.
        let last_user = self.history.iter().rposition(|(is_user, _)| *is_user);
        for (index, (is_user, content)) in self.history.iter().enumerate() {
            if *is_user
                && Some(index) == last_user
                && let Some(screen) = screen
            {
                messages.push(serde_json::json!({
                    "role": "user",
                    "content": [
                        {"type": "text", "text": content},
                        {"type": "image_url", "image_url": {"url": screen}},
                    ],
                }));
                continue;
            }
            messages.push(serde_json::json!({
                "role": if *is_user { "user" } else { "assistant" },
                "content": content,
            }));
        }
        messages
    }
}

fn spawn_llm(
    config: LlmConfig,
    messages: Vec<serde_json::Value>,
) -> Receiver<Result<String, String>> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let body = serde_json::json!({
            "model": config.model,
            "messages": messages,
            "temperature": 0.85,
            "max_tokens": 120,
        });
        let result = ureq::post(&config.url)
            .timeout(Duration::from_secs(25))
            .set("Authorization", &format!("Bearer {}", config.key))
            .set("Content-Type", "application/json")
            .send_json(body)
            .map_err(|error| error.to_string())
            .and_then(|response| {
                response
                    .into_json::<serde_json::Value>()
                    .map_err(|error| error.to_string())
            })
            .and_then(|value| {
                value
                    .get("choices")
                    .and_then(|choices| choices.get(0))
                    .and_then(|choice| choice.get("message"))
                    .and_then(|message| message.get("content"))
                    .and_then(|content| content.as_str())
                    .map(str::to_owned)
                    .ok_or_else(|| "response did not contain a message".to_owned())
            });
        let _ = sender.send(result);
    });
    receiver
}

fn sentiment_mood(text: &str) -> Option<Mood> {
    let lower = text.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| lower.contains(needle));
    if has(&[
        "sedih",
        "capek",
        "lelah",
        "sad",
        "tired",
        "exhausted",
        "cry",
    ]) {
        Some(Mood::Sad)
    } else if has(&["marah", "kesal", "angry", "annoyed", "mad", "hate"]) {
        Some(Mood::Angry)
    } else if has(&["sayang", "suka", "love", "cinta", "like you"]) {
        Some(Mood::Affection)
    } else if has(&[
        "halo", "hai", "hi", "hello", "hey", "cantik", "lucu", "cute",
    ]) {
        Some(Mood::Happy)
    } else {
        None
    }
}

fn local_hour() -> u32 {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let offset = std::env::var("RP_TZ_OFFSET")
        .ok()
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(7);
    let hours = seconds as i64 / 3600 + offset;
    (hours.rem_euclid(24)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(now: f32) -> Context<'static> {
        Context {
            now,
            idle_seconds: Some(0.0),
            foreground_process: None,
            busy: false,
        }
    }

    #[test]
    fn starts_with_a_greeting() {
        let partner = Partner::new(0.0);
        let speech = partner.speech(0.5).expect("greeting should be visible");
        assert!(!speech.text.is_empty());
        assert!(speech.alpha > 0.0);
    }

    #[test]
    fn petting_raises_affection_and_sets_expression() {
        let mut partner = Partner::new(0.0);
        let before = partner.affection;
        partner.pet(1.0);
        assert!(partner.affection > before);
        assert_eq!(partner.expression(1.0), Expression::Affection);
    }

    #[test]
    fn remembers_a_name() {
        let mut partner = Partner::new(0.0);
        partner.chat(1.0, "namaku Nao");
        assert_eq!(partner.user_name.as_deref(), Some("Nao"));
        partner.chat(2.0, "siapa namaku?");
        let speech = partner.speech(2.1).expect("reply should be visible");
        assert!(speech.text.contains("Nao"));
    }

    #[test]
    fn speech_fades_out() {
        let partner = Partner::new(0.0);
        assert!(partner.speech(100.0).is_none());
    }

    #[test]
    fn screen_image_is_attached_to_the_latest_user_message() {
        let mut partner = Partner::new(0.0);
        partner.history.push((true, "first".to_owned()));
        partner.history.push((false, "reply".to_owned()));
        partner.history.push((true, "look at this".to_owned()));
        let image = "data:image/jpeg;base64,abc";
        let messages = partner.request_messages(partner.system_prompt(true), Some(image));
        assert_eq!(messages.len(), 4);
        assert!(messages[1]["content"].is_string());
        assert_eq!(messages[3]["role"], "user");
        assert_eq!(messages[3]["content"][0]["text"], "look at this");
        assert_eq!(messages[3]["content"][1]["image_url"]["url"], image);

        let text_only = partner.request_messages(partner.system_prompt(false), None);
        assert!(
            text_only
                .iter()
                .skip(1)
                .all(|message| message["content"].is_string())
        );
    }

    #[test]
    fn quiet_observation_failure_and_success_do_not_pollute_history() {
        let mut partner = Partner::new_with_language(0.0, Language::English);
        partner.llm = None;
        partner.history.clear();
        partner.speech = None;

        let (sender, receiver) = mpsc::channel::<Result<String, String>>();
        sender.send(Err("offline".to_owned())).expect("send error");
        partner.pending = Some(receiver);
        partner.pending_observation = true;
        partner.expression_hold = Some(ExpressionHold {
            expression: Expression::Thinking,
            until: 100.0,
        });
        partner.poll_llm(10.0);
        assert!(partner.pending.is_none());
        assert!(partner.expression_hold.is_none());
        assert!(partner.speech.is_none());
        assert!(partner.history.is_empty());

        let (sender, receiver) = mpsc::channel::<Result<String, String>>();
        sender
            .send(Ok("That looks like a tricky bug.".to_owned()))
            .expect("send reply");
        partner.pending = Some(receiver);
        partner.pending_observation = true;
        partner.poll_llm(20.0);
        assert!(partner.pending.is_none());
        assert_eq!(
            partner.speech.as_ref().map(|speech| speech.text.as_str()),
            Some("That looks like a tricky bug.")
        );
        assert!(partner.history.is_empty());
    }

    #[test]
    fn a_real_question_replaces_a_pending_observation() {
        let mut partner = Partner::new_with_language(0.0, Language::English);
        partner.llm = None;
        partner.history.clear();
        let (sender, receiver) = mpsc::channel::<Result<String, String>>();
        partner.pending = Some(receiver);
        partner.pending_observation = true;
        partner.chat_with_screen(10.0, "hello there", None);
        assert!(partner.pending.is_none());
        assert_eq!(partner.history.len(), 2);
        assert!(partner.history[0].0);
        assert_eq!(partner.history[0].1, "hello there");
        drop(sender);
    }

    #[test]
    fn default_snapshot_keeps_starting_affection() {
        assert!((PartnerSnapshot::default().affection - 0.35).abs() < 1e-6);
    }

    #[test]
    fn snapshot_restores_name_mood_and_history() {
        let mut partner = Partner::new(0.0);
        partner.chat(1.0, "namaku Nao");
        partner.affection = 0.81;
        partner.mood = Mood::Happy;
        let snapshot = partner.snapshot();
        assert_eq!(snapshot.user_name.as_deref(), Some("Nao"));
        assert!(snapshot.history.iter().any(|(from_user, _)| *from_user));

        let mut restored = Partner::new(0.0);
        restored.restore(&snapshot, 10.0);
        assert_eq!(restored.user_name.as_deref(), Some("Nao"));
        assert!((restored.affection - 0.81).abs() < 1e-6);
        assert_eq!(restored.mood, Mood::Happy);
        assert_eq!(restored.mood_until, 100.0);
        assert_eq!(restored.history, snapshot.history);
        assert_eq!(restored.last_user_message.as_deref(), Some("namaku Nao"));
        assert_eq!(restored.snapshot(), snapshot);
    }

    #[test]
    fn restore_sanitizes_bad_values() {
        let mut partner = Partner::new(0.0);
        let snapshot = PartnerSnapshot {
            user_name: Some("   ".to_owned()),
            affection: f32::NAN,
            mood: Mood::Neutral,
            history: (0..20)
                .map(|index| (true, format!("pesan {index}")))
                .collect(),
        };
        partner.restore(&snapshot, 0.0);
        assert!(partner.user_name.is_none());
        assert!((partner.affection - 0.35).abs() < 1e-6);
        assert_eq!(partner.history.len(), 12);
        assert_eq!(partner.history.last().unwrap().1, "pesan 19");
    }

    #[test]
    fn busy_context_does_not_start_a_new_proactive_line() {
        let mut partner = Partner::new(0.0);
        // Let the startup greeting expire first.
        partner.speech = None;
        partner.next_idle_line = 1.0;
        let mut ctx = context(2.0);
        ctx.busy = true;
        partner.tick(ctx);
        assert!(partner.speech.is_none());
    }
}
