//! The text of one session's line, from the feed's routes.
//!
//! The line leads with the gateway's own phase, untranslated, then what
//! the patch tells: the byte count always, the estimated tokens once the
//! gateway has learned a rate, the attempt and fallback only once a retry
//! has happened, the time to first content, the generation rate (running
//! while a reply streams) and the request's total time once the gateway
//! reports them, the request's purpose when the gateway names one, and
//! the last try's error.
//! A finished request keeps its line: it stays until the session's next
//! request replaces it.
//!
//! ```text
//! started 󰳿 0 B
//! attempt: anthropic/claude-opus-5-5 󰳿 0 B
//! responding: anthropic/claude-opus-5-5 󰳿 12.1 KB ≈ 234 tok  1.9s 󰓅 162 tok/s
//! attempt_done: anthropic/claude-opus-5-5 󰳿 21.5 KB ≈ 480 tok · attempt 2 · fallback  0.8s 󰓅 152 tok/s  2.8s · error: quota used up
//! done: anthropic/claude-opus-5-5 󰳿 12.1 KB ≈ 234 tok  1.9s 󰓅 162 tok/s  3.4s
//! done (compact): anthropic/claude-opus-5-5 󰳿 12.1 KB ≈ 234 tok  1.9s 󰓅 162 tok/s  3.4s
//! ```
//!
//! Both the order of the fields and each field's dressing — the text
//! before and after its value, spaces, separators and icons alike — are
//! the user's: `[style] order = [...]` and `[style.<field>] prefix /
//! suffix` in config.toml, a missing key keeping the shipped default.
//!
//! The fields, bare, are another shape: `magpie-status fields
//! phase,provider,model` reads just those — undressed, joined by single
//! spaces — for a status line (ccline) that lays each field out as its
//! own item, colored and worded its own way.

use serde::{Deserialize, Deserializer};

/// The icons each figure leads with, ccline's Nerd Font set: a disk for
/// the byte count, its clock for the time to first token, its speedometer
/// for the rate, and a timer for the total.
pub const ICON_BYTES: char = '\u{f0cff}';
pub const ICON_TTFT: char = '\u{f251}';
pub const ICON_TPS: char = '\u{f04c5}';
pub const ICON_TOTAL: char = '\u{e384}';

/// One field's dressing: what leads and trails its value whenever the
/// field is shown at all. An absent field shows neither.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub prefix: String,
    pub suffix: String,
}

impl Part {
    fn new(prefix: impl Into<String>, suffix: impl Into<String>) -> Part {
        Part {
            prefix: prefix.into(),
            suffix: suffix.into(),
        }
    }

    fn wrap(&self, value: &str) -> String {
        format!("{}{value}{}", self.prefix, self.suffix)
    }
}

impl Default for Part {
    fn default() -> Part {
        Part::new("", "")
    }
}

/// The dressing of a field the style keeps no part for: none, so the
/// value reads bare wherever it shows.
const NONE: Part = Part {
    prefix: String::new(),
    suffix: String::new(),
};

/// A field of the line, by its config name (`order = ["provider", "model",
/// "bytes", ...]`). The full list: phase, kind, provider, model, bytes,
/// tok, attempt, fallback, ttft, tps, total, error, placeholder. The last
/// is not a route's field but the session's greeting — the usage template
/// a session with no request yet reads — and in a `fields` selection it
/// stands for that greeting alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Field {
    Phase,
    Kind,
    Provider,
    Model,
    Bytes,
    Tok,
    Attempt,
    Fallback,
    Ttft,
    Tps,
    Total,
    Error,
    /// The account or key that answered, the ledger's word for it.
    Account,
    /// A provider seat's real sign-in, where its account name is only
    /// a label.
    SeatUser,
    /// The model id the request went out under, when another than the
    /// asked one.
    Wire,
    /// The provider an aggregator said answered behind it.
    Upstream,
    /// The reasoning level the try was sent at.
    Effort,
    /// The service tier the try went out at.
    Tier,
    /// Why the try before this one failed and rests, when the next is
    /// a fallback's story.
    RestWhy,
    /// When that try is back.
    RestUntil,
    /// The counted input tokens of the try that answered, once done
    /// (tok is the running estimate until then).
    InTok,
    /// Its counted output tokens.
    OutTok,
    /// Its counted cache-read tokens.
    CacheRead,
    /// Its counted cache-write tokens.
    CacheWrite,
    /// The routing group's name, when the model resolved to a group.
    Group,
    /// The rule that decided it, counting from 1.
    Rule,
    /// The client that asked.
    Client,
    Placeholder,
}

/// The line's dressing, field by field. The defaults are the shipped
/// look; config.toml can order and dress the fields its own way:
///
/// ```toml
/// [style]
/// order = ["provider", "model", "bytes", "tok", "ttft", "tps", "total"]
///
/// [style.bytes]
/// prefix = ""
///
/// [style.tok]
/// prefix = " ~ "
/// suffix = ""
/// ```
///
/// `order` names the fields in the order the line joins them; a field
/// left out of it never shows — the way to hide one.
#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    pub order: Vec<Field>,
    pub phase: Part,
    pub kind: Part,
    pub provider: Part,
    pub model: Part,
    pub bytes: Part,
    pub tok: Part,
    pub attempt: Part,
    pub fallback: Part,
    pub ttft: Part,
    pub tps: Part,
    pub total: Part,
    pub error: Part,
    pub account: Part,
    pub seat_user: Part,
    pub wire: Part,
    pub upstream: Part,
    pub effort: Part,
    pub tier: Part,
    pub rest_why: Part,
    pub rest_until: Part,
    pub in_tok: Part,
    pub out_tok: Part,
    pub cache_read_tok: Part,
    pub cache_write_tok: Part,
    pub group: Part,
    pub rule: Part,
    pub client: Part,
    /// The placeholder's template, as `[style.placeholder] template` —
    /// None until a config names one, then the placeholder is this style's
    /// greeting and no other. `[subagent]` leaves it None: a subagent
    /// line has no placeholder.
    pub placeholder: Option<String>,
}

impl Style {
    /// One field's dressed value, whatever the field: the part the style
    /// keeps for it, wrapped around the value. Every field the feed has
    /// a part — the wider ones' defaults are empty, so they read bare
    /// until a config dresses them.
    pub fn wrap(&self, field: Field, value: &str) -> String {
        let part = match field {
            Field::Phase => &self.phase,
            Field::Kind => &self.kind,
            Field::Provider => &self.provider,
            Field::Model => &self.model,
            Field::Bytes => &self.bytes,
            Field::Tok => &self.tok,
            Field::Attempt => &self.attempt,
            Field::Fallback => &self.fallback,
            Field::Ttft => &self.ttft,
            Field::Tps => &self.tps,
            Field::Total => &self.total,
            Field::Error => &self.error,
            Field::Account => &self.account,
            Field::SeatUser => &self.seat_user,
            Field::Wire => &self.wire,
            Field::Upstream => &self.upstream,
            Field::Effort => &self.effort,
            Field::Tier => &self.tier,
            Field::RestWhy => &self.rest_why,
            Field::RestUntil => &self.rest_until,
            Field::InTok => &self.in_tok,
            Field::OutTok => &self.out_tok,
            Field::CacheRead => &self.cache_read_tok,
            Field::CacheWrite => &self.cache_write_tok,
            Field::Group => &self.group,
            Field::Rule => &self.rule,
            Field::Client => &self.client,
            Field::Placeholder => &NONE,
        };
        part.wrap(value)
    }

    /// The shipped subagent look: what a subagent line needs while the
    /// subagent works — the phase, its reply's size and estimate, the
    /// rate, and a failure's text — not the session line's ledger.
    pub fn subagent() -> Style {
        Style {
            order: vec![
                Field::Phase,
                Field::Bytes,
                Field::Tok,
                Field::Tps,
                Field::Error,
            ],
            ..Style::default()
        }
    }
}

impl Default for Style {
    fn default() -> Style {
        Style {
            order: vec![
                Field::Phase,
                Field::Kind,
                Field::Provider,
                Field::Model,
                Field::Bytes,
                Field::Tok,
                Field::Attempt,
                Field::Fallback,
                Field::Ttft,
                Field::Tps,
                Field::Total,
                Field::Error,
            ],
            phase: Part::new("", ""),
            kind: Part::new(" (", ")"),
            provider: Part::new(": ", ""),
            model: Part::new("/", ""),
            bytes: Part::new(format!(" {ICON_BYTES} "), ""),
            tok: Part::new(" ≈ ", " tok"),
            attempt: Part::new(" · attempt ", ""),
            fallback: Part::new(" · ", ""),
            ttft: Part::new(format!(" {ICON_TTFT} "), ""),
            tps: Part::new(format!(" {ICON_TPS} "), " tok/s"),
            total: Part::new(format!(" {ICON_TOTAL} "), ""),
            error: Part::new(" · error: ", ""),
            // the wider fields: bare until a config dresses them
            account: Part::default(),
            seat_user: Part::default(),
            wire: Part::default(),
            upstream: Part::default(),
            effort: Part::default(),
            tier: Part::default(),
            rest_why: Part::default(),
            rest_until: Part::default(),
            in_tok: Part::default(),
            out_tok: Part::default(),
            cache_read_tok: Part::default(),
            cache_write_tok: Part::default(),
            group: Part::default(),
            rule: Part::default(),
            client: Part::default(),
            placeholder: None,
        }
    }
}

/// config.toml's `[style]`: every key optional, and a key given without
/// its sibling keeps the sibling's shipped default — `[style.tok] prefix
/// = " ~ "` alone leaves the suffix `" tok"` in place. (Serde's own
/// `#[serde(default)]` would fill the missing sibling with an empty
/// string instead, which is not the same thing.)
impl<'de> Deserialize<'de> for Style {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Style, D::Error> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct RawPart {
            prefix: Option<String>,
            suffix: Option<String>,
        }

        // the config's keys are the fields' names as the feed spells
        // them (camelCase), so a field with a snake_case Rust name says
        // so; cacheRead/cacheWrite carry no tok suffix in the config
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Raw {
            order: Option<Vec<Field>>,
            phase: Option<RawPart>,
            kind: Option<RawPart>,
            provider: Option<RawPart>,
            model: Option<RawPart>,
            bytes: Option<RawPart>,
            tok: Option<RawPart>,
            attempt: Option<RawPart>,
            fallback: Option<RawPart>,
            ttft: Option<RawPart>,
            tps: Option<RawPart>,
            total: Option<RawPart>,
            error: Option<RawPart>,
            account: Option<RawPart>,
            #[serde(rename = "seatUser")]
            seat_user: Option<RawPart>,
            wire: Option<RawPart>,
            upstream: Option<RawPart>,
            effort: Option<RawPart>,
            tier: Option<RawPart>,
            #[serde(rename = "restWhy")]
            rest_why: Option<RawPart>,
            #[serde(rename = "restUntil")]
            rest_until: Option<RawPart>,
            #[serde(rename = "inTok")]
            in_tok: Option<RawPart>,
            #[serde(rename = "outTok")]
            out_tok: Option<RawPart>,
            #[serde(rename = "cacheRead")]
            cache_read_tok: Option<RawPart>,
            #[serde(rename = "cacheWrite")]
            cache_write_tok: Option<RawPart>,
            group: Option<RawPart>,
            rule: Option<RawPart>,
            client: Option<RawPart>,
            /// The greeting's own key, not a dressing: `[style.placeholder]
            /// template = "…"`. No prefix/suffix here — the placeholder is
            /// whole text, not a wrapped value.
            placeholder: Option<PlaceholderTemplate>,
        }

        /// `[style.placeholder]`: the template alone.
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct PlaceholderTemplate {
            template: Option<String>,
        }

        fn merge(base: Part, raw: Option<RawPart>) -> Part {
            match raw {
                Some(r) => Part {
                    prefix: r.prefix.unwrap_or(base.prefix),
                    suffix: r.suffix.unwrap_or(base.suffix),
                },
                None => base,
            }
        }

        let raw = Raw::deserialize(d)?;
        let base = Style::default();
        Ok(Style {
            order: raw.order.unwrap_or(base.order),
            phase: merge(base.phase, raw.phase),
            kind: merge(base.kind, raw.kind),
            provider: merge(base.provider, raw.provider),
            model: merge(base.model, raw.model),
            bytes: merge(base.bytes, raw.bytes),
            tok: merge(base.tok, raw.tok),
            attempt: merge(base.attempt, raw.attempt),
            fallback: merge(base.fallback, raw.fallback),
            ttft: merge(base.ttft, raw.ttft),
            tps: merge(base.tps, raw.tps),
            total: merge(base.total, raw.total),
            error: merge(base.error, raw.error),
            account: merge(base.account, raw.account),
            seat_user: merge(base.seat_user, raw.seat_user),
            wire: merge(base.wire, raw.wire),
            upstream: merge(base.upstream, raw.upstream),
            effort: merge(base.effort, raw.effort),
            tier: merge(base.tier, raw.tier),
            rest_why: merge(base.rest_why, raw.rest_why),
            rest_until: merge(base.rest_until, raw.rest_until),
            in_tok: merge(base.in_tok, raw.in_tok),
            out_tok: merge(base.out_tok, raw.out_tok),
            cache_read_tok: merge(base.cache_read_tok, raw.cache_read_tok),
            cache_write_tok: merge(base.cache_write_tok, raw.cache_write_tok),
            group: merge(base.group, raw.group),
            rule: merge(base.rule, raw.rule),
            client: merge(base.client, raw.client),
            placeholder: raw.placeholder.and_then(|p| p.template),
        })
    }
}

/// One route as the patched gateway tells it: its id, which session and
/// which of the session's subagents made it, the phase, the request's
/// purpose, the last try's vendor/model, its error, its failure flag, and
/// the running totals.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Route {
    pub id: String,
    pub session: String,
    /// The Claude Code subagent the request is of; "" for the
    /// conversation's own turns.
    pub sub: String,
    pub kind: String,
    pub provider: String,
    pub model: String,
    pub phase: String,
    pub bytes: i64,
    #[serde(rename = "estTok")]
    pub est_tok: i64,
    pub attempt: i64,
    pub fallback: bool,
    #[serde(rename = "ttft_ms")]
    pub ttft_ms: i64,
    pub ms: i64,
    pub failed: bool,
    pub error: String,
    /// When the reply's content last came, epoch milliseconds. A
    /// `responding` event carries it while `ms` is still 0, so the
    /// elapsed time (and the rate) can be worked out from it.
    #[serde(rename = "contentAt")]
    pub content_at: i64,
    /// The request's start, RFC 3339. With `content_at` it gives the
    /// elapsed time of a reply still streaming.
    pub time: String,
    /// The account or key that answered, the usage ledger's word for
    /// it (its providerKeyName); "" for a provider seat with none.
    #[serde(rename = "providerKeyName")]
    pub provider_key_name: String,
    /// The seat's kind: "account", "key" or "provider".
    #[serde(rename = "seatKind")]
    pub seat_kind: String,
    /// A provider seat's real sign-in, where its key name is only a
    /// label (Codex's own sign-in).
    #[serde(rename = "seatUser")]
    pub seat_user: String,
    /// The model id the request went out to the vendor under, when
    /// that is another than the asked one (a renamed or mapped model).
    pub wire: String,
    /// The provider an aggregator said answered behind it (OpenRouter's
    /// DeepInfra, Novita …).
    pub upstream: String,
    /// The reasoning level the try was sent at, fitted to its model.
    pub effort: String,
    /// The service tier the try went out at (fast, ultrafast, default).
    pub tier: String,
    /// Why the try before this one failed and rests, when the next is
    /// the story of a fallback: failQuota, failRate, …
    #[serde(rename = "restWhy")]
    pub rest_why: String,
    /// When that try is back, RFC 3339.
    #[serde(rename = "restUntil")]
    pub rest_until: String,
    /// The counted input tokens of the try that answered, the ledger's
    /// figure once done (est_tok is the running estimate until then).
    #[serde(rename = "inTok")]
    pub in_tok: i64,
    /// Its counted output tokens.
    #[serde(rename = "outTok")]
    pub out_tok: i64,
    /// Its counted cache-read tokens.
    #[serde(rename = "cacheRead")]
    pub cache_read_tok: i64,
    /// Its counted cache-write tokens.
    #[serde(rename = "cacheWrite")]
    pub cache_write_tok: i64,
    /// The routing group's name, when the model resolved to a group.
    pub group: String,
    /// The rule that decided it, counting from 1; 0 for none.
    pub rule: i64,
    /// The client that asked (Claude Code, Codex, …).
    pub client: String,
}

impl Route {
    /// The line's text, the fields in `style.order`, each dressed by its
    /// `style` part. A field that isn't shown (an estimate still 0, no
    /// retry, no error) shows neither its prefix nor its suffix.
    /// `error_max_chars` truncates the error text, 0 for none. A field
    /// this route doesn't show may take it from `finished` — the last
    /// route of the session that did — so a running request's line keeps
    /// the previous reply's counted tokens and total while it streams.
    pub fn line(&self, error_max_chars: usize, style: &Style, finished: Option<&Route>) -> String {
        let mut text = String::new();
        for field in &style.order {
            if let Some(value) = self.value(*field, error_max_chars, finished) {
                text.push_str(&style.wrap(*field, &value));
            }
        }
        text
    }

    /// One field's bare value, None when this route doesn't show the field
    /// (an estimate still 0, no retry, no error). The value carries no
    /// dressing — no prefix, no suffix, no unit — so a `fields` selection
    /// reads it as its own status item, worded and colored there. A field
    /// that only a finished request has — the counted tokens, the total —
    /// falls to `finished` (the session's last done route) while this one
    /// still streams, so the figures stay up until new ones replace them.
    pub fn value(
        &self,
        field: Field,
        error_max_chars: usize,
        finished: Option<&Route>,
    ) -> Option<String> {
        // a field this running route can't show yet — the counted tokens,
        // the total — borrows the session's last finished request's, so
        // the figures stay up while the new one streams
        if !matches!(
            field,
            Field::InTok | Field::OutTok | Field::CacheRead | Field::CacheWrite | Field::Total
        ) || finished.is_none()
        {
            return self.value_own(field, error_max_chars);
        }
        match self.value_own(field, error_max_chars) {
            Some(v) => Some(v),
            None => match finished {
                Some(r) => r.value_own(field, error_max_chars),
                None => None,
            },
        }
    }

    /// The value as this route alone can tell it, no finished fallback.
    fn value_own(&self, field: Field, error_max_chars: usize) -> Option<String> {
        Some(match field {
            Field::Phase => self.phase.clone(),
            Field::Kind if !self.kind.is_empty() => self.kind.clone(),
            Field::Provider if !self.provider.is_empty() => self.provider.clone(),
            Field::Model if !self.model.is_empty() => self.model.clone(),
            Field::Bytes => fmt_bytes(self.bytes),
            Field::Tok if self.est_tok > 0 => self.est_tok.to_string(),
            Field::Attempt if self.attempt > 1 => self.attempt.to_string(),
            Field::Fallback if self.fallback => "fallback".into(),
            Field::Ttft if self.ttft_ms > 0 => format!("{:.1}s", self.ttft_ms as f64 / 1000.0),
            Field::Tps => self.tok_rate()?.to_string(),
            Field::Total if self.ms > 0 => fmt_secs(self.ms),
            Field::Error if !self.error.is_empty() => truncate(&self.error, error_max_chars),
            Field::Account if !self.provider_key_name.is_empty() => self.provider_key_name.clone(),
            Field::SeatUser if !self.seat_user.is_empty() => self.seat_user.clone(),
            Field::Wire if !self.wire.is_empty() => self.wire.clone(),
            Field::Upstream if !self.upstream.is_empty() => self.upstream.clone(),
            Field::Effort if !self.effort.is_empty() => self.effort.clone(),
            Field::Tier if !self.tier.is_empty() => self.tier.clone(),
            Field::RestWhy if !self.rest_why.is_empty() => self.rest_why.clone(),
            Field::RestUntil if !self.rest_until.is_empty() => self.rest_until.clone(),
            Field::InTok if self.in_tok > 0 => fmt_tok(self.in_tok),
            Field::OutTok if self.out_tok > 0 => fmt_tok(self.out_tok),
            Field::CacheRead if self.cache_read_tok > 0 => fmt_tok(self.cache_read_tok),
            Field::CacheWrite if self.cache_write_tok > 0 => fmt_tok(self.cache_write_tok),
            Field::Group if !self.group.is_empty() => self.group.clone(),
            Field::Rule if self.rule > 0 => self.rule.to_string(),
            Field::Client if !self.client.is_empty() => self.client.clone(),
            _ => return None,
        })
    }

    /// The generation rate in tokens per second: the estimate over the
    /// time spent after the first content. None without a streamed
    /// reply — a non-streamed one reports neither a ttft nor a rate.
    /// While a reply is still `responding`, `ms` is 0 and the elapsed
    /// time comes from the content's last arrival instead, so the line
    /// shows a running rate rather than waiting for `done`.
    fn tok_rate(&self) -> Option<i64> {
        let gen_ms = self.elapsed_ms()? - self.ttft_ms;
        if self.est_tok <= 0 || self.ttft_ms <= 0 || gen_ms <= 0 {
            return None;
        }
        let rate = (self.est_tok as f64 * 1000.0 / gen_ms as f64).round() as i64;
        (rate > 0).then_some(rate)
    }

    /// How long the request has run: its total once finished, else from
    /// its start to the content's last arrival. None when neither is
    /// known (a route whose `time` doesn't parse).
    fn elapsed_ms(&self) -> Option<i64> {
        if self.ms > 0 {
            return Some(self.ms);
        }
        let start = epoch_ms(&self.time)?;
        (self.content_at > start).then_some(self.content_at - start)
    }

    /// Whether this event may take over the session's line. Only a route
    /// that has shown a reply (a ttft or a token estimate) or failed may:
    /// a quiet success or an agent-canceled call is a non-streamed helper
    /// — Claude Code's title generation and the like — and its line would
    /// only push the last real reply's totals off the status line. The
    /// gateway's `failed` already leaves cancellations out (a real error
    /// sets it, a canceled try does not), so bare error text does not
    /// count; a cancel of a reply that was already shown still changes
    /// its line, because that route is on it.
    pub fn worth_showing(&self) -> bool {
        self.ttft_ms > 0 || self.est_tok > 0 || self.failed
    }
}

/// The first `max` characters of `s`, ending in "…" when cut; `max` 0
/// keeps the whole text.
fn truncate(s: &str, max: usize) -> String {
    if max == 0 || s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push('…');
    out
}

/// A counted token figure (a try's actuals, once done): its own number
/// below a thousand, then k to one decimal with the trailing zero
/// dropped (7.2k, 284k, 1.2M) — a count stays a count, only shortened.
fn fmt_tok(n: i64) -> String {
    if n < 1000 {
        return n.to_string();
    }
    if n < 1_000_000 {
        let tenths = (n * 10 + 500) / 1000;
        return if tenths % 10 == 0 {
            format!("{}k", tenths / 10)
        } else {
            format!("{}.{}k", tenths / 10, tenths % 10)
        };
    }
    let tenths = (n + 50_000) / 100_000;
    if tenths % 10 == 0 {
        format!("{}M", tenths / 10)
    } else {
        format!("{}.{}M", tenths / 10, tenths % 10)
    }
}

/// The byte count in its largest unit: whole B below a KiB, KB below a
/// MiB, MB above — one decimal place when fractional, never GB (a
/// route's reply stays far below one).
fn fmt_bytes(n: i64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    // KB reads to one decimal, MB to two: an item's worth is the same,
    // and the pair's trailing zeros are dropped either way
    if n < 1024 * 1024 {
        let tenths = (n * 10 + 512) / 1024;
        return if tenths % 10 == 0 {
            format!("{} KB", tenths / 10)
        } else {
            format!("{}.{} KB", tenths / 10, tenths % 10)
        };
    }
    let hundredths = (n * 100 + 1024 * 512) / (1024 * 1024);
    let whole = hundredths / 100;
    match hundredths % 100 {
        0 => format!("{whole} MB"),
        d if d % 10 == 0 => format!("{whole}.{} MB", d / 10),
        d => format!("{whole}.{d:02} MB"),
    }
}

/// A duration in seconds: one decimal below a minute, minutes and whole
/// seconds above (a long request's total reads better as "1m 05s").
fn fmt_secs(ms: i64) -> String {
    if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        format!("{}m {:02}s", ms / 60_000, (ms % 60_000) / 1000)
    }
}

/// An RFC 3339 timestamp as epoch milliseconds: `2026-12-04T08:10:58.1Z`.
/// The feed writes UTC with a `Z`, so a numeric offset is refused rather
/// than misread; a fraction is taken to the millisecond. None when the
/// text isn't that shape.
fn epoch_ms(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    if b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let num = |from: usize, to: usize| -> Option<i64> {
        let s = text.get(from..to)?;
        s.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse().ok())
            .flatten()
    };
    let (year, month, day) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hour, minute, second) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let mut i = 19;
    let mut millis = 0;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let start = i;
        while b.get(i).is_some_and(|c| c.is_ascii_digit()) {
            i += 1;
        }
        if i == start || i - start > 9 {
            return None;
        }
        let digits = &text[start..i];
        let mut frac: i64 = digits.parse().ok()?;
        for _ in digits.len()..3 {
            frac *= 10;
        }
        for _ in 3..digits.len() {
            frac /= 10;
        }
        millis = frac;
    }
    if b.get(i) != Some(&b'Z') || i + 1 != b.len() {
        return None;
    }
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    // days from 1970-01-01 (Howard Hinnant's civil_from_days, inverted)
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + hour) * 60 + minute) * 60_000 + second * 1000 + millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(phase: &str) -> Route {
        Route {
            phase: phase.into(),
            ..Default::default()
        }
    }

    /// The line under the shipped style.
    fn line(r: &Route, max: usize) -> String {
        r.line(max, &Style::default(), None)
    }

    #[test]
    fn the_icons_are_cclines_nerd_font_glyphs() {
        assert_eq!(ICON_BYTES, '\u{f0cff}');
        assert_eq!(ICON_TTFT, '\u{f251}');
        assert_eq!(ICON_TPS, '\u{f04c5}');
        assert_eq!(ICON_TOTAL, '\u{e384}');
    }

    #[test]
    fn every_phase_renders_raw() {
        for phase in [
            "started",
            "attempt",
            "responding",
            "attempt_done",
            "done",
            "dropped",
        ] {
            assert_eq!(line(&route(phase), 0), format!("{phase} {ICON_BYTES} 0 B"));
        }
    }

    #[test]
    fn provider_and_model_are_named() {
        let mut r = route("attempt");
        r.provider = "anthropic".into();
        r.model = "claude-opus-5-5".into();
        assert_eq!(
            line(&r, 0),
            format!("attempt: anthropic/claude-opus-5-5 {ICON_BYTES} 0 B")
        );
        // each stands alone: a missing one shows neither its own text nor
        // its dressing
        r.model.clear();
        assert_eq!(line(&r, 0), format!("attempt: anthropic {ICON_BYTES} 0 B"));
        r.provider.clear();
        r.model = "claude-opus-5-5".into();
        assert_eq!(
            line(&r, 0),
            format!("attempt/claude-opus-5-5 {ICON_BYTES} 0 B")
        );
    }

    #[test]
    fn bytes_stay_and_tokens_join() {
        let mut r = route("responding");
        r.provider = "p".into();
        r.model = "m".into();
        r.bytes = 123;
        assert_eq!(line(&r, 0), format!("responding: p/m {ICON_BYTES} 123 B"));
        r.est_tok = 50;
        assert_eq!(
            line(&r, 0),
            format!("responding: p/m {ICON_BYTES} 123 B ≈ 50 tok")
        );
        // the token count stays a raw number, never abbreviated
        r.est_tok = 2300;
        assert_eq!(
            line(&r, 0),
            format!("responding: p/m {ICON_BYTES} 123 B ≈ 2300 tok")
        );
    }

    #[test]
    fn the_done_line_keeps_its_totals() {
        let mut r = route("done");
        r.provider = "anthropic".into();
        r.model = "claude-opus-5-5".into();
        r.bytes = 49_459;
        r.est_tok = 658;
        r.ttft_ms = 2685;
        r.ms = 6755;
        assert_eq!(
            line(&r, 0),
            format!(
                "done: anthropic/claude-opus-5-5 {ICON_BYTES} 48.3 KB ≈ 658 tok \
                 {ICON_TTFT} 2.7s {ICON_TPS} 162 tok/s {ICON_TOTAL} 6.8s"
            )
        );
    }

    #[test]
    fn a_non_streamed_done_line_tells_what_it_has() {
        // a non-streamed request: no ttft, no token estimate, no rate —
        // the byte count and the total time are what the gateway knows
        let mut r = route("done");
        r.provider = "anthropic".into();
        r.model = "claude-opus-5-5".into();
        r.bytes = 1252;
        r.ms = 2490;
        assert_eq!(
            line(&r, 0),
            format!("done: anthropic/claude-opus-5-5 {ICON_BYTES} 1.2 KB {ICON_TOTAL} 2.5s")
        );
    }

    #[test]
    fn the_kind_is_named_between_phase_and_provider() {
        let mut r = route("done");
        r.kind = "compact".into();
        assert_eq!(line(&r, 0), format!("done (compact) {ICON_BYTES} 0 B"));
        r.provider = "p".into();
        r.model = "m".into();
        assert_eq!(line(&r, 0), format!("done (compact): p/m {ICON_BYTES} 0 B"));
    }

    #[test]
    fn no_rate_or_total_without_a_finished_stream() {
        let mut r = route("responding");
        r.est_tok = 500;
        r.ttft_ms = 800;
        // ms still 0 and no start told: the request has not finished and
        // there is nothing to count the elapsed time from
        assert_eq!(
            line(&r, 0),
            format!("responding {ICON_BYTES} 0 B ≈ 500 tok {ICON_TTFT} 0.8s")
        );
        // ms equals ttft: no time spent generating, no meaningful rate
        r.ms = 800;
        assert_eq!(
            line(&r, 0),
            format!("responding {ICON_BYTES} 0 B ≈ 500 tok {ICON_TTFT} 0.8s {ICON_TOTAL} 0.8s")
        );
    }

    #[test]
    fn a_streaming_reply_shows_a_running_rate() {
        // a live `responding` event: ms is 0, and the elapsed time is the
        // start to the content's last arrival (2.9s), less the 0.8s ttft
        let mut r = route("responding");
        r.time = "2026-12-04T08:10:58.100Z".into();
        r.ttft_ms = 800;
        r.content_at = epoch_ms(&r.time).unwrap() + 2_900;
        r.est_tok = 500;
        assert_eq!(
            line(&r, 0),
            format!("responding {ICON_BYTES} 0 B ≈ 500 tok {ICON_TTFT} 0.8s {ICON_TPS} 238 tok/s")
        );
        // the total is the finished request's alone: a streaming line
        // shows the rate but no elapsed total
        assert!(!line(&r, 0).contains(ICON_TOTAL));
        // once the request finishes, its own ms is what counts
        r.ms = 4000;
        assert_eq!(
            line(&r, 0),
            format!(
                "responding {ICON_BYTES} 0 B ≈ 500 tok {ICON_TTFT} 0.8s \
                 {ICON_TPS} 156 tok/s {ICON_TOTAL} 4.0s"
            )
        );
    }

    #[test]
    fn a_time_that_does_not_parse_gives_no_running_rate() {
        for bad in ["", "2026-12-04", "2026-12-04T08:10:58+08:00", "not a time"] {
            let mut r = route("responding");
            r.time = bad.into();
            r.ttft_ms = 800;
            r.content_at = 1_796_371_862_454;
            r.est_tok = 500;
            assert_eq!(
                line(&r, 0),
                format!("responding {ICON_BYTES} 0 B ≈ 500 tok {ICON_TTFT} 0.8s"),
                "time {bad:?} gave a rate"
            );
        }
    }

    #[test]
    fn an_rfc3339_time_reads_as_epoch_milliseconds() {
        assert_eq!(epoch_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch_ms("1970-01-01T00:00:01.5Z"), Some(1500));
        assert_eq!(
            epoch_ms("2026-12-04T08:10:58.100835579Z"),
            Some(1_796_371_858_100)
        );
        // a leap day, and a leap second
        assert_eq!(epoch_ms("2024-02-29T00:00:00Z"), Some(1_709_164_800_000));
        assert_eq!(epoch_ms("2016-12-31T23:59:60Z"), Some(1_483_228_800_000));
    }

    #[test]
    fn secs_read_as_seconds_then_minutes() {
        assert_eq!(fmt_secs(0), "0.0s");
        assert_eq!(fmt_secs(2490), "2.5s");
        assert_eq!(fmt_secs(59_949), "59.9s");
        assert_eq!(fmt_secs(60_000), "1m 00s");
        assert_eq!(fmt_secs(65_000), "1m 05s");
        assert_eq!(fmt_secs(6_755_000), "112m 35s");
    }

    #[test]
    fn byte_units() {
        assert_eq!(fmt_bytes(0), "0 B");
        assert_eq!(fmt_bytes(123), "123 B");
        assert_eq!(fmt_bytes(1023), "1023 B");
        // KB keeps one decimal, MB reads to two, trailing zeros dropped
        assert_eq!(fmt_bytes(1024), "1 KB");
        assert_eq!(fmt_bytes(1536), "1.5 KB");
        assert_eq!(fmt_bytes(13452), "13.1 KB");
        assert_eq!(fmt_bytes(1024 * 1024 - 1), "1024 KB");
        assert_eq!(fmt_bytes(1024 * 1024), "1 MB");
        assert_eq!(fmt_bytes(2_300_000), "2.19 MB");
        assert_eq!(fmt_bytes(2 * 1024 * 1024 + 51 * 1024), "2.05 MB");
        assert_eq!(fmt_bytes(10 * 1024 * 1024), "10 MB");
        // never GB: a big count stays in MB
        assert_eq!(fmt_bytes(3 * 1024 * 1024 * 1024), "3072 MB");
    }

    #[test]
    fn attempt_and_fallback_only_on_retry() {
        let mut r = route("attempt");
        r.attempt = 1;
        assert_eq!(line(&r, 0), format!("attempt {ICON_BYTES} 0 B"));
        r.phase = "attempt_done".into();
        r.attempt = 2;
        r.fallback = true;
        r.ttft_ms = 820;
        assert_eq!(
            line(&r, 0),
            format!("attempt_done {ICON_BYTES} 0 B · attempt 2 · fallback {ICON_TTFT} 0.8s")
        );
    }

    #[test]
    fn the_error_is_told_and_truncated() {
        let mut r = route("attempt_done");
        r.error = "quota used up".into();
        let base = format!("attempt_done {ICON_BYTES} 0 B · error: ");
        assert_eq!(line(&r, 0), format!("{base}quota used up"));
        assert_eq!(line(&r, 8), format!("{base}quota us…"));
        // a text within the limit is kept whole
        r.error = "denied".into();
        assert_eq!(line(&r, 8), format!("{base}denied"));
        // multibyte text is cut by characters, not bytes
        r.error = "供应商拒绝了这个请求".into();
        assert_eq!(line(&r, 3), format!("{base}供应商…"));
    }

    #[test]
    fn the_style_dresses_every_shown_field() {
        let mut r = route("done");
        r.provider = "p".into();
        r.model = "m".into();
        r.kind = "compact".into();
        r.bytes = 2048;
        r.est_tok = 300;
        r.attempt = 2;
        r.fallback = true;
        r.ttft_ms = 1500;
        r.ms = 4000;
        let style = Style {
            order: Style::default().order,
            phase: Part::new("<", ">"),
            kind: Part::new("[", "]"),
            provider: Part::new(" ", "!"),
            model: Part::new("|", ""),
            bytes: Part::new("b=", ""),
            tok: Part::new(" t=", "T"),
            attempt: Part::new(" a=", "A"),
            fallback: Part::new(" ", ""),
            ttft: Part::new(" f=", ""),
            tps: Part::new(" r=", "R"),
            total: Part::new(" e=", ""),
            error: Part::new(" !", ""),
            ..Style::default()
        };
        assert_eq!(
            r.line(0, &style, None),
            "<done>[compact] p!|mb=2 KB t=300T a=2A fallback f=1.5s r=120R e=4.0s"
        );
    }

    #[test]
    fn the_order_is_the_styles() {
        let mut r = route("done");
        r.provider = "p".into();
        r.model = "m".into();
        r.bytes = 2048;
        r.est_tok = 300;
        r.ttft_ms = 1500;
        r.ms = 4000;
        let mut style = Style {
            order: vec![
                Field::Total,
                Field::Tps,
                Field::Ttft,
                Field::Tok,
                Field::Bytes,
                Field::Provider,
                Field::Model,
                Field::Phase,
            ],
            ..Style::default()
        };
        assert_eq!(
            r.line(0, &style, None),
            format!(
                " {ICON_TOTAL} 4.0s {ICON_TPS} 120 tok/s {ICON_TTFT} 1.5s ≈ 300 tok {ICON_BYTES} 2 KB: p/mdone"
            )
        );
        // a field left out of the order never shows
        style.order = vec![Field::Phase, Field::Bytes];
        assert_eq!(r.line(0, &style, None), format!("done {ICON_BYTES} 2 KB"));
    }

    #[test]
    fn a_partial_style_keeps_each_unwritten_key() {
        // only a prefix given: the sibling suffix keeps its default
        let style: Style =
            toml::from_str("[tok]\nprefix = \" ~ \"\n\n[attempt]\nsuffix = \"!\"\n").unwrap();
        assert_eq!(style.tok.prefix, " ~ ");
        assert_eq!(style.tok.suffix, " tok");
        assert_eq!(style.attempt.prefix, " · attempt ");
        assert_eq!(style.attempt.suffix, "!");
        // and the untouched fields are the shipped ones
        assert_eq!(style.ttft, Style::default().ttft);
        assert_eq!(style.order, Style::default().order);
        // the labels are the config's now: drop them and the numbers stand
        // bare
        let mut r = route("done");
        r.est_tok = 300;
        r.ttft_ms = 1500;
        r.ms = 4000;
        let bare: Style = toml::from_str(
            "[tok]\nsuffix = \"\"\n\n[tps]\nsuffix = \"\"\n\n[attempt]\nprefix = \" \"\n",
        )
        .unwrap();
        r.attempt = 2;
        assert_eq!(
            r.line(0, &bare, None),
            format!(
                "done {ICON_BYTES} 0 B ≈ 300 2 {ICON_TTFT} 1.5s {ICON_TPS} 120 {ICON_TOTAL} 4.0s"
            )
        );
    }

    #[test]
    fn an_absent_field_shows_no_dressing() {
        let mut r = route("responding");
        r.bytes = 100;
        let mut style = Style::default();
        for (part, mark) in [
            (&mut style.kind, "K["),
            (&mut style.provider, "P["),
            (&mut style.model, "M["),
            (&mut style.tok, "TOK["),
            (&mut style.attempt, "ATT["),
            (&mut style.fallback, "FB["),
            (&mut style.ttft, "TTFT["),
            (&mut style.tps, "TPS["),
            (&mut style.total, "TOT["),
            (&mut style.error, "ERR["),
        ] {
            *part = Part::new(mark, "]");
        }
        let text = r.line(0, &style, None);
        for mark in [
            "K[", "P[", "M[", "TOK[", "ATT[", "FB[", "TTFT[", "TPS[", "TOT[", "ERR[",
        ] {
            assert!(!text.contains(mark), "{mark} leaked into {text:?}");
        }
        assert!(text.ends_with(" 100 B"), "{text:?}");
    }

    #[test]
    fn a_responding_event_from_the_feed_reads_its_rate() {
        // the feed's own bytes for a live `responding` event: `ms` absent,
        // `time` and `contentAt` telling how long it has been streaming
        let text = r#"{"id":"mx8bzh1q","time":"2026-12-04T08:10:58.100835579Z",
            "agent":"claude","provider":"anthropic","model":"claude-opus-5-5",
            "attempt":1,"fallback":false,"phase":"responding","ttft_ms":2879,
            "session":"s1","bytes":6155,"contentAt":1796371862454,"estTok":174}"#;
        let r: Route = serde_json::from_str(text).unwrap();
        // 174 tokens over the 1.475 s between the ttft and the content's
        // last arrival
        assert_eq!(
            r.line(0, &Style::default(), None),
            format!(
                "responding: anthropic/claude-opus-5-5 {ICON_BYTES} 6 KB ≈ 174 tok \
                 {ICON_TTFT} 2.9s {ICON_TPS} 118 tok/s"
            )
        );
    }

    #[test]
    fn the_camel_case_config_keys_dress_their_fields() {
        // [style.inTok] etc. are spelled the feed's way; serde must not
        // let them fall to the floor for a Rust name's underscore
        let raw = r#"
inTok = { prefix = " in ", suffix = "" }
outTok = { prefix = " out ", suffix = "" }
cacheRead = { prefix = " cr ", suffix = "" }
cacheWrite = { prefix = " cw ", suffix = "" }
seatUser = { prefix = " su ", suffix = "" }
restWhy = { prefix = " rw ", suffix = "" }
restUntil = { prefix = " ru ", suffix = "" }
"#;
        let style: Style = toml::from_str(raw).unwrap();
        assert_eq!(style.in_tok.prefix, " in ");
        assert_eq!(style.out_tok.prefix, " out ");
        assert_eq!(style.cache_read_tok.prefix, " cr ");
        assert_eq!(style.cache_write_tok.prefix, " cw ");
        assert_eq!(style.seat_user.prefix, " su ");
        assert_eq!(style.rest_why.prefix, " rw ");
        assert_eq!(style.rest_until.prefix, " ru ");
    }

    #[test]
    fn a_running_request_borrows_the_last_finished_figures() {
        let mut r = Route {
            phase: "responding".into(),
            provider: "p".into(),
            model: "m".into(),
            bytes: 100,
            est_tok: 20,
            ttft_ms: 500,
            time: "2026-12-07T03:00:00Z".into(),
            ..Default::default()
        };
        let done = Route {
            phase: "done".into(),
            in_tok: 306,
            out_tok: 188,
            cache_read_tok: 280_896,
            ms: 7786,
            ..Default::default()
        };
        let v = |f: Field| r.value(f, 0, Some(&done));
        // the counted figures and the total come from the finished route
        assert_eq!(v(Field::InTok).as_deref(), Some("306"));
        assert_eq!(v(Field::OutTok).as_deref(), Some("188"));
        assert_eq!(v(Field::CacheRead).as_deref(), Some("280.9k"));
        assert_eq!(v(Field::Total).as_deref(), Some("7.8s"));
        // the running values stay the running route's own
        assert_eq!(v(Field::Tok).as_deref(), Some("20"));
        assert_eq!(v(Field::Bytes).as_deref(), Some("100 B"));
        // with no finished route behind, the fields are simply absent
        let v0 = |f: Field| r.value(f, 0, None);
        assert_eq!(v0(Field::InTok), None);
        assert_eq!(v0(Field::Total), None);
        // a route that has finished shows its own figures, never the
        // previous request's
        r.phase = "done".into();
        r.in_tok = 55;
        r.ms = 4000;
        let own = |f: Field| r.value(f, 0, Some(&done));
        assert_eq!(own(Field::InTok).as_deref(), Some("55"));
        assert_eq!(own(Field::Total).as_deref(), Some("4.0s"));
    }

    #[test]
    fn counted_tokens_read_k_or_m_past_a_thousand() {
        let f = |n: i64| fmt_tok(n);
        assert_eq!(f(0), "0");
        assert_eq!(f(999), "999");
        assert_eq!(f(1000), "1k");
        assert_eq!(f(1499), "1.5k");
        assert_eq!(f(1501), "1.5k");
        assert_eq!(f(280896), "280.9k");
        assert_eq!(f(999999), "1000k"); // a count stays in k until a million
        assert_eq!(f(1_000_000), "1M");
        assert_eq!(f(1_234_567), "1.2M");
    }

    #[test]
    fn a_done_event_reads_the_seats_account_and_the_try_actuals() {
        // the feed's own bytes for a finished request after the
        // account/fallback patch: the seat's account in the ledger's
        // word, the try's actuals, and the counted tokens of the try
        // that answered
        let text = r#"{"id":"mx8bzh1q","time":"2026-12-06T04:49:31Z","agent":"claude",
            "provider":"anthropic","model":"claude-opus-5-5","providerKeyName":"seat-two",
            "seatKind":"key","effort":"max","tier":"default",
            "restWhy":"failQuota","restUntil":"2026-12-06T05:23:29Z",
            "inTok":306,"outTok":188,"cacheRead":280896,"cacheWrite":0,
            "attempt":2,"fallback":true,"phase":"done","ms":7786,"ttft_ms":5850,
            "session":"s1","group":"my-group","rule":3,"client":"claude",
            "wire":"claude-opus-5-5-1017","upstream":"vendor-x","bytes":6155,"estTok":174}"#;
        let r: Route = serde_json::from_str(text).unwrap();
        let v = |f: Field| r.value(f, 0, None);
        assert_eq!(v(Field::Account).as_deref(), Some("seat-two"));
        assert_eq!(v(Field::SeatUser), None); // a key seat: no sign-in
        assert_eq!(v(Field::Effort).as_deref(), Some("max"));
        assert_eq!(v(Field::Tier).as_deref(), Some("default"));
        assert_eq!(v(Field::RestWhy).as_deref(), Some("failQuota"));
        assert_eq!(v(Field::RestUntil).as_deref(), Some("2026-12-06T05:23:29Z"));
        assert_eq!(v(Field::InTok).as_deref(), Some("306"));
        assert_eq!(v(Field::OutTok).as_deref(), Some("188"));
        assert_eq!(v(Field::CacheRead).as_deref(), Some("280.9k"));
        assert_eq!(v(Field::CacheWrite), None); // 0: not counted, not shown
        assert_eq!(v(Field::Wire).as_deref(), Some("claude-opus-5-5-1017"));
        assert_eq!(v(Field::Upstream).as_deref(), Some("vendor-x"));
        assert_eq!(v(Field::Group).as_deref(), Some("my-group"));
        assert_eq!(v(Field::Rule).as_deref(), Some("3"));
        assert_eq!(v(Field::Client).as_deref(), Some("claude"));
        // a selection words the pair as one id with the account beside:
        // the fields path answers bare values, so its wording lives in
        // the caller's template
        assert_eq!(
            [
                v(Field::Provider),
                v(Field::Model),
                v(Field::Account),
                v(Field::Effort)
            ],
            [
                Some("anthropic".into()),
                Some("claude-opus-5-5".into()),
                Some("seat-two".into()),
                Some("max".into())
            ]
        );
    }
}
