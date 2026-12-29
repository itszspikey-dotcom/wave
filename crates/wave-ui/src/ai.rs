//! Turns a description into a Studio effect using an AI the user already has:
//! Claude Code on this PC, or Google's Gemini with the user's own key.
//!
//! The AI only ever returns layer settings, never code.

use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Deserialize;
use wave_native::studio::{Direction, Layer, LayerKind, Shape, StudioEffect};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Tried in order: the lighter ones are usually free when the first is busy.
const GEMINI_MODELS: [&str; 3] = [
    "gemini-flash-latest",
    "gemini-flash-lite-latest",
    "gemini-3.5-flash-lite",
];
const TIMEOUT: Duration = Duration::from_secs(90);

const INSTRUCTIONS: &str = r#"You design RGB lighting effects for a PC. The canvas is the whole PC.
An effect is a stack of layers, bottom layer first; upper layers cover lower ones.
Kinds:
- "Solid": one colour everywhere (no speed, size or direction)
- "Gradient": "colour" and "second" sliding into each other (speed, direction)
- "Wave": rolling bands of "colour", transparent between them (speed, size, direction)
- "Sparks": small twinkling flashes of "colour", transparent between them (speed, size)
- "Breathing": "colour" fading in and out over everything (speed)
- "Comet": one streak of "colour" crossing, transparent elsewhere (speed, size = tail length, direction).
  "bounce": true makes it go back and forth (use this for scanners and visors), "blur" 0-100 = how soft it is,
  "own_trail": true draws the tail in "second" instead
- "Radar": an arm of "colour" sweeping round the middle with a fading trail (speed, size = trail length)
- "Sonar": rings of "colour" spreading out from the middle (speed, size = distance between rings)
- "Targets": a few spots of "colour" appearing here and there. speed = how often new ones appear, size = how big,
  "amount" 0-100 = how many at once, "randomness" 0-100 = how irregular, "shape" = "Dot" or "Triangle",
  "reveal": true keeps them hidden until a Radar arm passes over them
Use Targets, not Sparks, for blips, contacts or a handful of objects.
For anything circular, such as radar, sonar, ripples or pulses from the centre, use Radar or Sonar.
colour and second are [red, green, blue], 0-255. speed and size are 0-100.
direction is "Right", "Left", "Up" or "Down".
Use 1 to 5 layers. The bottom layer should be Solid or Gradient so no light is left dark.
Reply with one JSON object and nothing else, for example:
{"name":"Deep sea","layers":[{"kind":"Gradient","colour":[0,20,90],"second":[0,90,120],"speed":15,"direction":"Right"},{"kind":"Wave","colour":[90,220,255],"speed":25,"size":50,"direction":"Right"}]}
The description of the effect to design follows."#;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Provider {
    Claude,
    Gemini,
}

impl Provider {
    pub fn label(self) -> &'static str {
        match self {
            Provider::Claude => "Claude",
            Provider::Gemini => "Gemini",
        }
    }
}

#[derive(Deserialize)]
struct Reply {
    name: Option<String>,
    layers: Vec<ReplyLayer>,
}

#[derive(Deserialize)]
struct ReplyLayer {
    kind: LayerKind,
    colour: [u8; 3],
    second: Option<[u8; 3]>,
    speed: Option<u8>,
    size: Option<u8>,
    direction: Option<Direction>,
    amount: Option<u8>,
    randomness: Option<u8>,
    shape: Option<Shape>,
    reveal: Option<bool>,
    bounce: Option<bool>,
    blur: Option<u8>,
    own_trail: Option<bool>,
}

/// Reads the effect out of an AI's answer, which may have words around it.
fn parse(answer: &str) -> Result<StudioEffect, String> {
    let unusable = || "the AI did not send back an effect; try wording it differently".to_string();
    let start = answer.find('{').ok_or_else(unusable)?;
    let end = answer.rfind('}').filter(|end| *end > start).ok_or_else(unusable)?;
    let reply: Reply = serde_json::from_str(&answer[start..=end]).map_err(|_| unusable())?;
    let layers: Vec<Layer> = reply
        .layers
        .into_iter()
        .take(8)
        .map(|l| {
            let base = Layer::new(l.kind);
            Layer {
                colour: l.colour,
                second: l.second.unwrap_or(base.second),
                speed: l.speed.unwrap_or(base.speed).min(100),
                size: l.size.unwrap_or(base.size).min(100),
                direction: l.direction.unwrap_or(base.direction),
                amount: l.amount.unwrap_or(base.amount).min(100),
                randomness: l.randomness.unwrap_or(base.randomness).min(100),
                shape: l.shape.unwrap_or(base.shape),
                reveal: l.reveal.unwrap_or(base.reveal),
                bounce: l.bounce.unwrap_or(base.bounce),
                blur: l.blur.unwrap_or(base.blur).min(100),
                own_trail: l.own_trail.unwrap_or(base.own_trail),
                ..base
            }
        })
        .collect();
    if layers.is_empty() {
        return Err(unusable());
    }
    let name: String = reply
        .name
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(40)
        .collect();
    let name = name.trim();
    Ok(StudioEffect {
        name: if name.is_empty() { crate::i18n::tr("AI effect") } else { name }.to_string(),
        layers,
        clock: 0.0,
    })
}

/// Blocks while the AI thinks; call it away from the window's thread.
pub fn design(provider: Provider, description: &str) -> Result<StudioEffect, String> {
    let answer = match provider {
        Provider::Claude => ask_claude(description)?,
        Provider::Gemini => ask_gemini(description)?,
    };
    parse(&answer)
}

fn wave_folder() -> Result<PathBuf, String> {
    let folder = std::env::var_os("LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join("WaveOpen"))
        .ok_or("LOCALAPPDATA is not set")?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    Ok(folder)
}

/// Runs a program with `input` on its standard input. Gives up after a while.
fn run(mut command: Command, input: &str) -> Result<String, String> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input.as_bytes()).map_err(|e| e.to_string())?;
    }
    // Drained on their own threads so a long answer cannot stall the program.
    fn drain(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut text);
            }
            String::from_utf8_lossy(&text).into_owned()
        })
    }
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let started = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => break status,
            None if started.elapsed() > TIMEOUT => {
                let _ = child.kill();
                return Err("the AI took too long to answer".into());
            }
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    let out = out.join().unwrap_or_default();
    if status.success() {
        return Ok(out);
    }
    let err = err.join().unwrap_or_default();
    let message = if err.trim().is_empty() { out } else { err };
    Err(message.trim().chars().take(200).collect())
}

fn claude_program() -> Option<PathBuf> {
    let under = |var: &str, rest: &str| Some(PathBuf::from(std::env::var_os(var)?).join(rest));
    [
        under("USERPROFILE", r".local\bin\claude.exe"),
        under(
            "APPDATA",
            r"npm\node_modules\@anthropic-ai\claude-code\bin\claude.exe",
        ),
    ]
    .into_iter()
    .flatten()
    .find(|p| p.is_file())
}

fn ask_claude(description: &str) -> Result<String, String> {
    let program = claude_program().ok_or("Claude Code is not installed on this PC")?;
    // An empty folder, so it picks up nothing from any project.
    let folder = wave_folder()?.join("ai");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let mut command = Command::new(program);
    // Wave runs as administrator: Claude gets no tools and no add-ons, so it
    // can only answer with text.
    command
        .args(["-p", "--safe-mode", "--tools", "", "--strict-mcp-config"])
        .args(["--no-session-persistence", "--model", "sonnet"])
        .args(["--system-prompt", INSTRUCTIONS])
        .current_dir(folder);
    run(command, description).map_err(|e| format!("Claude: {e}"))
}

fn ask_gemini(description: &str) -> Result<String, String> {
    let key = gemini_key().ok_or("add your Gemini key first")?;
    let request = serde_json::json!({
        "systemInstruction": { "parts": [{ "text": INSTRUCTIONS }] },
        "contents": [{ "parts": [{ "text": description }] }],
        "generationConfig": { "responseMimeType": "application/json" }
    });
    let body = wave_folder()?.join("ai-request.json");
    std::fs::write(&body, request.to_string()).map_err(|e| e.to_string())?;

    // Windows' own curl. The key goes in through standard input, so it never
    // shows in the list of running programs.
    let system = std::env::var_os("SystemRoot").ok_or("SystemRoot is not set")?;
    let curl = PathBuf::from(system).join(r"System32\curl.exe");
    let mut answer = Err("Gemini gave no answer".to_string());
    for model in GEMINI_MODELS {
        let mut command = Command::new(&curl);
        command
            .args(["--silent", "--show-error", "--max-time", "60", "--config", "-"])
            .args(["--header", "Content-Type: application/json", "--data-binary"])
            .arg(format!("@{}", body.display()))
            .arg(format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent"
            ));
        answer = run(command, &format!("header = \"x-goog-api-key: {key}\"\n"))
            .map_err(|e| format!("Gemini: {e}"));
        if !answer.as_deref().is_ok_and(busy) {
            break;
        }
    }
    let _ = std::fs::remove_file(&body);
    gemini_text(&answer?)
}

/// Whether this model is overloaded or used up, so another is worth a try.
fn busy(response: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(response)
        .is_ok_and(|v| matches!(v["error"]["code"].as_u64(), Some(429 | 500 | 503)))
}

fn gemini_text(response: &str) -> Result<String, String> {
    let value: serde_json::Value =
        serde_json::from_str(response).map_err(|_| "Gemini sent an unreadable answer")?;
    if let Some(message) = value["error"]["message"].as_str() {
        let short: String = message.chars().take(200).collect();
        return Err(format!("Gemini: {short}"));
    }
    value["candidates"][0]["content"]["parts"]
        .as_array()
        .map(|parts| parts.iter().filter_map(|p| p["text"].as_str()).collect())
        .ok_or_else(|| "Gemini gave no answer".into())
}

// --- The Gemini key, kept encrypted for this Windows account ----------------

fn key_path() -> Result<PathBuf, String> {
    Ok(wave_folder()?.join("gemini.key"))
}

pub fn has_gemini_key() -> bool {
    key_path().is_ok_and(|p| p.is_file())
}

/// Saves a pasted key. Anything that does not look like one is refused.
pub fn save_gemini_key(pasted: &str) -> Result<(), String> {
    let key = pasted.trim();
    let plausible = (20..=200).contains(&key.len())
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if !plausible {
        return Err("that does not look like a key; copy it again from Google AI Studio".into());
    }
    let sealed = protect(key.as_bytes(), true).ok_or("Windows could not encrypt the key")?;
    std::fs::write(key_path()?, sealed).map_err(|e| e.to_string())
}

pub fn remove_gemini_key() {
    if let Ok(path) = key_path() {
        let _ = std::fs::remove_file(path);
    }
}

fn gemini_key() -> Option<String> {
    let sealed = std::fs::read(key_path().ok()?).ok()?;
    String::from_utf8(protect(&sealed, false)?).ok()
}

/// Windows' per-account encryption, either way round.
fn protect(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into().ok()?,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // SAFETY: `input` borrows `data` for the call; Windows allocates `output`,
    // which is copied and then freed here.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                &mut output,
            )
        };
        if ok == 0 || output.pbData.is_null() {
            return None;
        }
        let copy = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Some(copy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_with_words_around_it_still_reads() {
        let effect = parse(
            "Sure!\n```json\n{\"name\":\"Plum\",\"layers\":[{\"kind\":\"Wave\",\"colour\":[90,0,200],\"speed\":250}]}\n```",
        )
        .unwrap();
        assert_eq!(effect.name, "Plum");
        assert_eq!(effect.layers[0].speed, 100);
        assert!(effect.layers[0].visible);
        assert!(parse("I cannot do that").is_err());
        assert!(parse("{\"layers\":[]}").is_err());
    }

    #[test]
    fn a_key_survives_encryption() {
        let sealed = protect(b"test-value-not-a-key", true).unwrap();
        assert_ne!(sealed, b"test-value-not-a-key");
        assert_eq!(protect(&sealed, false).unwrap(), b"test-value-not-a-key");
    }

    #[test]
    fn only_a_busy_model_is_skipped() {
        assert!(busy(r#"{"error":{"code":503,"message":"high demand"}}"#));
        assert!(!busy(r#"{"error":{"code":400,"message":"bad key"}}"#));
        assert!(!busy(r#"{"candidates":[]}"#));
    }

    #[test]
    fn gemini_errors_are_reported() {
        let error = gemini_text(r#"{"error":{"message":"bad key"}}"#).unwrap_err();
        assert_eq!(error, "Gemini: bad key");
    }
}
