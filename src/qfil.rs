//! QFIL raw programming (rawprogram*.xml / patch*.xml), port of
//! firehose_client.py:931-1000 (`elif cmd == "qfil"`) and
//! `find_bootable_partition` (py:141-154).
//!
//! Naming: element/attribute names and log strings are kept byte-identical to
//! the Python client so that the same firmware folders behave the same way.

use anyhow::Result;
use std::collections::HashMap;
use std::path::Path;

/// One parsed XML element: tag + attributes in source order (order matters:
/// Python re-serialises `<patch>` with `ElementTree.tostring`, which keeps the
/// attribute order of the source file).
pub struct XmlElem {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    /// Whitespace/text that follows the element in the source file. python
    /// parity: ElementTree.tostring(elem) appends elem.tail, so the wire bytes
    /// of a qfil <patch> command keep the source-file trailing whitespace.
    pub tail: String,
}

impl XmlElem {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Minimal scanner for `<tag ...>` / `<tag ... />` elements. The firmware XML
/// files are machine generated, flat and attribute-only, so a full XML DOM is
/// not needed (and avoids pulling another dependency).
pub fn parse_elements(text: &str, tag: &str) -> Vec<XmlElem> {
    let mut out = Vec::new();
    let needle = format!("<{tag}");
    let mut pos = 0usize;
    while let Some(rel) = text[pos..].find(&needle) {
        let start = pos + rel;
        let after = start + needle.len();
        // require a delimiter so "<program" doesn't match "<programs"
        let boundary_ok = text[after..]
            .chars()
            .next()
            .map(|c| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(false);
        if !boundary_ok {
            pos = after;
            continue;
        }
        // find the end of the start tag, honouring quoted attribute values
        let bytes = text.as_bytes();
        let mut i = after;
        let mut quote: Option<u8> = None;
        while i < bytes.len() {
            let c = bytes[i];
            match quote {
                Some(q) => {
                    if c == q {
                        quote = None;
                    }
                }
                None => match c {
                    b'"' | b'\'' => quote = Some(c),
                    b'>' => break,
                    _ => {}
                },
            }
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let body = &text[after..i];
        // tail = text between '>' and the next '<' (matches ET.iterparse elem.tail)
        let rest = &text[i + 1..];
        let tail_end = rest.find('<').unwrap_or(rest.len());
        out.push(XmlElem {
            tag: tag.to_string(),
            attrs: parse_attrs(body),
            tail: rest[..tail_end].to_string(),
        });
        pos = i + 1;
    }
    out
}

fn parse_attrs(body: &str) -> Vec<(String, String)> {
    let b = body.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        while i < b.len() && !is_name_start(b[i]) {
            i += 1;
        }
        let name_start = i;
        while i < b.len() && is_name_char(b[i]) {
            i += 1;
        }
        if name_start == i {
            break;
        }
        let name = String::from_utf8_lossy(&b[name_start..i]).to_string();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let q = b[i];
                i += 1;
                let val_start = i;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                let val = String::from_utf8_lossy(&b[val_start..i]).to_string();
                if i < b.len() {
                    i += 1; // closing quote
                }
                out.push((name, val));
            }
        }
    }
    out
}

fn is_name_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_'
}

fn is_name_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-' || c == b':' || c == b'.'
}

/// python parity: `start_sector` may be `NUM_DISK_SECTORS`, an arithmetic
/// expression using it (py:951-956 removes '.' then eval()s), or plain digits.
pub fn eval_start_sector(expr: &str, num_disk_sectors: u64) -> Result<u64> {
    let mut e = expr.trim().to_string();
    if e.contains("NUM_DISK_SECTORS") {
        e = e.replace("NUM_DISK_SECTORS", &num_disk_sectors.to_string());
    }
    if e.contains('-') || e.contains('*') || e.contains('/') || e.contains('+') {
        // python parity: eval() with '.' stripped (e.g. "73728-34.")
        e = e.replace('.', "");
        return eval_arith(&e);
    }
    // python parity: int(start_sector) survives "0x..." only via int(...,0)? No:
    // python does int(start_sector) -> decimal only; keep decimal, but accept
    // 0x prefix as a convenience for hand-written XML.
    let t = e.trim();
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return Ok(u64::from_str_radix(h, 16)?);
    }
    Ok(t.parse::<u64>()?)
}

/// Tiny left-to-right integer arithmetic evaluator with * / precedence,
/// matching what `eval()` gives for the expressions found in rawprogram XMLs.
fn eval_arith(s: &str) -> Result<u64> {
    let b = s.as_bytes();
    let mut i = 0usize;
    let mut terms: Vec<u64> = Vec::new();
    let mut ops: Vec<u8> = Vec::new();
    let mut cur_term: Option<u64> = None;
    let mut cur_op = b'+';
    while i <= b.len() {
        if i == b.len() || b[i] == b'+' || b[i] == b'-' || b[i] == b'*' || b[i] == b'/' {
            let num_s = s[..i].trim_start_matches(|c: char| {
                c.is_ascii_whitespace() || c == '+' || c == '-' || c == '*' || c == '/'
            });
            // take the trailing numeric token only
            let token: String = num_s
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            let v: u64 = token.parse()?;
            let acc = match cur_term {
                Some(t) => match cur_op {
                    b'*' => t * v,
                    b'/' => {
                        if v == 0 {
                            anyhow::bail!("division by zero in start_sector expression");
                        }
                        t / v
                    }
                    _ => unreachable!(),
                },
                None => v,
            };
            if i == b.len() {
                terms.push(acc);
                break;
            }
            let op = b[i];
            if op == b'*' || op == b'/' {
                cur_term = Some(acc);
                cur_op = op;
            } else {
                terms.push(acc);
                ops.push(op);
                cur_term = None;
                cur_op = b'+';
            }
            i += 1;
        } else {
            i += 1;
        }
    }
    let mut total: i128 = terms[0] as i128;
    for (idx, op) in ops.iter().enumerate() {
        let v = terms[idx + 1] as i128;
        total = if *op == b'-' { total - v } else { total + v };
        // python eval() allows negatives and int(start_sector) then fails in
        // cmd_program; saturating to 0 here would silently write to sector 0.
        if total < 0 {
            anyhow::bail!("start_sector expression evaluates to a negative value ({total}) — refused");
        }
    }
    Ok(total as u64)
}

/// python parity (py:141-154): the bootloader partition of a rawprogram set.
/// Returns Err when several bootloaders are found (python logs an error and
/// returns -1, which qfil treats as "no bootable drive to set").
fn find_bootable_partition(rawprograms: &[String], imagedir: &str) -> Result<Option<u32>> {
    let mut part: Option<u32> = None;
    for xml in rawprograms {
        let filename = Path::new(imagedir).join(xml);
        let text = match std::fs::read_to_string(&filename) {
            Ok(t) => t,
            Err(_) => continue,
        };
        for elem in parse_elements(&text, "program") {
            let label = elem.get("label").unwrap_or("");
            if label == "xbl" || label == "xbl_a" || label == "sbl1" {
                if part.is_some() {
                    eprintln!("[FIREHOSE] multiple bootloader found!");
                    return Err(anyhow::anyhow!("multiple bootloader found!"));
                }
                part = elem.get("physical_partition_number").and_then(|p| p.parse().ok());
            }
        }
    }
    Ok(part)
}

/// Full QFIL flow. `rawprogram`/`patch` are comma-separated file names,
/// resolved relative to `imagedir`.
pub fn run<F>(fh: &mut F, rawprogram: &str, patch: &str, imagedir: &str, ss: u32) -> Result<bool>
where
    F: QfilHost,
{
    let mut success = true;
    let rawprograms: Vec<String> =
        rawprogram.split(',').filter(|s| !s.is_empty()).map(|s| s.to_string()).collect();
    let patches: Vec<String> =
        patch.split(',').filter(|s| !s.is_empty()).map(|s| s.to_string()).collect();

    println!("[qfil] raw programming...");
    let mut lunsizes: HashMap<u32, u64> = HashMap::new();
    for xml in &rawprograms {
        let filename = Path::new(imagedir).join(xml);
        if !filename.exists() {
            eprintln!("[qfil:warn] File : {} not found.", filename.display());
            success = false;
            continue;
        }
        println!("[qfil] programming {}", xml);
        let text = std::fs::read_to_string(&filename)?;
        for elem in parse_elements(&text, "program") {
            let file = elem.get("filename").unwrap_or("");
            if file.is_empty() {
                continue;
            }
            let image = Path::new(imagedir).join(file);
            if !image.is_file() {
                eprintln!("[qfil:err] {} doesn't exist!", image.display());
                success = false;
                continue;
            }
            let partition_number: u32 = elem
                .get("physical_partition_number")
                .unwrap_or("0")
                .trim()
                .parse()
                .unwrap_or(0);
            // python: num_disk_sectors = self.firehose.getlunsize(partition_number)
            let num_disk_sectors = match lunsizes.get(&partition_number) {
                Some(v) => *v,
                None => {
                    let v = match fh.gpt_total_sectors(partition_number, ss) {
                        Ok(v) => v,
                        Err(e) => {
                            eprintln!("[qfil:err] {e}");
                            success = false;
                            continue;
                        }
                    };
                    lunsizes.insert(partition_number, v);
                    v
                }
            };
            let start_sector_str = elem.get("start_sector").unwrap_or("0");
            let start_sector = match eval_start_sector(start_sector_str, num_disk_sectors) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("[qfil:err] invalid start_sector {start_sector_str:?}: {e}");
                    success = false;
                    continue;
                }
            };
            println!(
                "[qfil] programming {} to partition({})@sector({})...",
                image.display(),
                partition_number,
                start_sector
            );
            if !fh.program_file(partition_number, start_sector, &image.to_string_lossy())? {
                success = false;
            }
        }
    }
    println!("[qfil] raw programming ok.");

    println!("[qfil] patching...");
    for xml in &patches {
        let filename = Path::new(imagedir).join(xml);
        println!("[qfil] patching with {}", xml);
        if !filename.exists() {
            eprintln!("[qfil:warn] File : {} not found.", filename.display());
            success = false;
            continue;
        }
        let text = std::fs::read_to_string(&filename)?;
        for elem in parse_elements(&text, "patch") {
            let file = elem.get("filename").unwrap_or("");
            if file != "DISK" {
                continue;
            }
            let start_sector = elem.get("start_sector").unwrap_or("");
            let size_in_bytes = elem.get("size_in_bytes").unwrap_or("");
            println!(
                "[qfil] patching {} sector({}), size={}",
                file, start_sector, size_in_bytes
            );
            // python parity: ElementTree.tostring(elem) -> re-serialise the
            // <patch ... /> element with its original attribute order, plus the
            // element tail (source-file whitespace after "/>").
            let mut content = format!("<{}", elem.tag);
            for (k, v) in &elem.attrs {
                content.push_str(&format!(" {}=\"{}\"", k, v));
            }
            content.push_str(" />");
            content.push_str(&elem.tail);
            let cmd = format!("<?xml version=\"1.0\" ?><data>\n {} </data>", content);
            println!("{cmd}");
            if !fh.send_patch(&cmd)? {
                success = false;
            }
        }
    }
    println!("[qfil] patching ok");

    match find_bootable_partition(&rawprograms, imagedir) {
        Ok(Some(bootable)) => {
            if fh.set_bootable(bootable) {
                println!("[qfil] partition({bootable}) is now bootable\n");
            } else {
                println!("[qfil] set partition({bootable}) as bootable failed\n");
                success = false;
            }
        }
        Ok(None) => {}
        Err(_) => success = false,
    }
    Ok(success)
}

/// The pieces of the firehose client that qfil needs; implemented for
/// `Firehose` so qfil.rs stays testable with a fake host.
pub trait QfilHost {
    fn gpt_total_sectors(&mut self, lun: u32, ss: u32) -> Result<u64>;
    fn program_file(&mut self, lun: u32, start_sector: u64, filename: &str) -> Result<bool>;
    fn send_patch(&mut self, cmd: &str) -> Result<bool>;
    fn set_bootable(&mut self, partition: u32) -> bool;
}

impl QfilHost for crate::firehose::Firehose<'_> {
    fn gpt_total_sectors(&mut self, lun: u32, ss: u32) -> Result<u64> {
        match self.get_gpt(lun, Some(ss))? {
            Some((_, g)) => Ok(g.totalsectors),
            None => Err(anyhow::anyhow!("Couldn't parse GPT on lun {lun}")),
        }
    }

    fn program_file(&mut self, lun: u32, start_sector: u64, filename: &str) -> Result<bool> {
        self.cmd_program(lun, start_sector, filename, true)
    }

    fn send_patch(&mut self, cmd: &str) -> Result<bool> {
        // python: self.firehose.xmlsend(CMD) — response is not inspected
        self.xmlsend(cmd.as_bytes(), false);
        Ok(true)
    }

    fn set_bootable(&mut self, partition: u32) -> bool {
        self.cmd_setbootablestoragedrive(partition)
    }
}
