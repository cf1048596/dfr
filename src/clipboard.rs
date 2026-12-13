use anyhow::{Result, bail};
use std::io::Write;
use std::process::{Command, Stdio};

// copy with whatever the system has, falling back to the terminal's OSC 52
// returns a description of how it was copied
pub fn copy(text: &str) -> Result<&'static str> {
    let candidates: &[(&str, &[&str], &str)] = &[
        ("pbcopy", &[], "pbcopy"),
        ("wl-copy", &[], "wl-copy"),
        ("xclip", &["-selection", "clipboard"], "xclip"),
        ("xsel", &["--clipboard", "--input"], "xsel"),
        ("clip.exe", &[], "clip.exe"),
    ];

    for (program, args, name) in candidates {
        if pipe_to(program, args, text).is_ok() {
            return Ok(name);
        }
    }

    // works over ssh and in most modern terminals, but some cap the size
    let sequence = format!("\x1b]52;c;{}\x07", base64(text.as_bytes()));
    let mut stdout = std::io::stdout();
    stdout.write_all(sequence.as_bytes())?;
    stdout.flush()?;
    Ok("the terminal (OSC 52)")
}

fn pipe_to(program: &str, args: &[&str], text: &str) -> Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    child
        .stdin
        .take()
        .expect("stdin is piped")
        .write_all(text.as_bytes())?;
    if !child.wait()?.success() {
        bail!("{program} failed");
    }
    Ok(())
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64() {
        assert_eq!(super::base64(b"hi"), "aGk=");
        assert_eq!(super::base64(b"hey"), "aGV5");
        assert_eq!(super::base64(b"h"), "aA==");
    }
}
