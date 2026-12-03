//! Firehose protocol (XML over the bulk transport) — port of edlclient/Library/firehose.py,
//! covering the core commands: configure, read, program, erase, nop, reset, storage info.
use crate::transport::Transport;
use crate::xmlparser;
use anyhow::{anyhow, Result};

#[derive(Debug, Clone)]
pub struct FirehoseResponse {
    pub resp: bool,
    pub data: Vec<u8>,
    pub attrs: Vec<(String, String)>,
    pub log: Vec<String>,
    pub error: String,
}

#[derive(Debug, Clone)]
pub struct FirehoseConfig {
    pub memory_name: String,
    pub sector_size: u32,
    pub max_payload_size_to_target: u32,
    pub max_payload_size_from_target: u32,
    pub max_xml_size: u32,
    pub zlp_aware_host: u32,
    pub skip_storage_init: bool,
    pub skip_write: bool,
    pub pages_per_block: u32,
    pub target_name: String,
    pub version: String,
    pub max_lun: u32,
}

impl Default for FirehoseConfig {
    fn default() -> Self {
        Self {
            memory_name: "eMMC".into(), // python FirehoseConfig default (py:175)
            sector_size: 0,
            max_payload_size_to_target: 0x100000,
            max_payload_size_from_target: 8192, // python default (py:166)
            max_xml_size: 4096,
            zlp_aware_host: 1,
            skip_storage_init: false,
            skip_write: false,
            pages_per_block: 0,
            target_name: "Unknown".into(),
            version: "Unknown".into(),
            max_lun: 99, // python default maxlun=99 (py:176)
        }
    }
}

pub struct Firehose<'a> {
    pub cdc: &'a mut dyn Transport,
    pub cfg: FirehoseConfig,
    pub supported_functions: Vec<String>,
    pub skipresponse: bool,
    pub debug: bool,
}

fn attr<'r>(attrs: &'r [(String, String)], key: &str) -> Option<&'r str> {
    attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// Decode an ASCII hex string (no deps; python uses binascii.unhexlify).
fn decode_hex(s: &str) -> Result<Vec<u8>> {
    let s = s.trim();
    if s.len() % 2 != 0 {
        anyhow::bail!("odd hex length");
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len() / 2);
    for i in (0..b.len()).step_by(2) {
        let hi = (b[i] as char).to_digit(16).ok_or_else(|| anyhow::anyhow!("bad hex"))?;
        let lo = (b[i + 1] as char).to_digit(16).ok_or_else(|| anyhow::anyhow!("bad hex"))?;
        out.push(((hi << 4) | lo) as u8);
    }
    Ok(out)
}

/// Public wrapper for main.rs (pokehex).
pub fn decode_hex_pub(s: &str) -> Result<Vec<u8>> {
    decode_hex(s)
}

/// True when haystack contains any of the needles (bytes; python does `in`).
fn contains_any(haystack: &[u8], needles: &[&[u8]]) -> bool {
    needles.iter().any(|n| haystack.windows(n.len().max(1)).any(|w| w == *n))
}

fn ends_with(haystack: &[u8], suffix: &[u8]) -> bool {
    haystack.len() >= suffix.len() && &haystack[haystack.len() - suffix.len()..] == suffix
}

impl<'a> Firehose<'a> {
    pub fn new(cdc: &'a mut dyn Transport) -> Self {
        Self { cdc, cfg: FirehoseConfig::default(), supported_functions: Vec::new(), skipresponse: false, debug: false }
    }

    /// Drain pending loader boot output before the first command, exactly like
    /// python firehose.connect(): read until an empty read or a complete
    /// <response ...></data> is seen; collect LOG lines meanwhile.
    pub fn connect(&mut self) {
        let mut info: Vec<String> = Vec::new();
        loop {
            let v = self.cdc.read(0x10000, 50).unwrap_or_default();
            if v.is_empty() {
                break;
            }
            if v.windows(9).any(|w| w == b"</data>") {
                info.extend(xmlparser::getlog(&v));
                break;
            }
            info.extend(xmlparser::getlog(&v));
        }
        for line in &info {
            println!("[firehose] {line}");
        }
        // python parity (py:1178-1200): collect the function names that follow
        // the "Supported Functions:" banner until "End of supported functions",
        // and also handle the single-line "Functions: a b c" form.
        let mut supfunc = false;
        for line in &info {
            let low = line.to_lowercase();
            if supfunc && !low.contains("end of supported functions") {
                let rs = line.replace('\n', "");
                let rs = rs.trim();
                let rs = rs.strip_prefix("INFO: ").unwrap_or(rs);
                if !rs.is_empty() {
                    self.supported_functions.push(rs.to_string());
                }
            }
            if low.contains("supported functions") {
                supfunc = true;
                if low.contains("program") {
                    if let Some(idx) = line.find("Functions: ") {
                        for val in line[idx + 11..].split(' ') {
                            if !val.is_empty() {
                                self.supported_functions.push(val.to_string());
                            }
                        }
                        supfunc = false;
                    }
                }
            }
        }
    }

    fn read_until_response(&mut self, _timeout_ms: u32) -> Vec<u8> {
        // python parity (py:271-281): read until "<response value" arrives;
        // give up only after 3 CONSECUTIVE empty reads with 50 ms sleeps —
        // not a fixed deadline (slow ACKs like large erase keep streaming).
        // Hard safety cap: 120 s.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        let mut rdata = Vec::new();
        let mut counter = 0;
        while std::time::Instant::now() < deadline {
            let tmp = self.cdc.read(0x10000, 200).unwrap_or_default();
            if tmp.is_empty() {
                counter += 1;
                if counter > 3 {
                    break;
                }
            } else {
                counter = 0;
                rdata.extend_from_slice(&tmp);
                if find_sub(&rdata, b"<response value").is_some() {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        rdata
    }

    /// Parse "Sector size in XML X does not match disk sector size Y" → Some(Y).
fn parse_sector_mismatch(err: &str) -> Option<u32> {
    let i = err.find("does not match disk sector size")?;
    let tail = &err[i + "does not match disk sector size".len()..];
    let num: String = tail.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
    num.parse().ok()
}

pub fn xmlsend(&mut self, data: &[u8], skipresponse: bool) -> FirehoseResponse {
        let _ = self.cdc.write(&data[..data.len().min(self.cfg.max_xml_size as usize)]);
        if skipresponse {
            return FirehoseResponse { resp: true, data: Vec::new(), attrs: Vec::new(), log: Vec::new(), error: String::new() };
        }
        let rdata = self.read_until_response(4000);
        let attrs = xmlparser::getresponse(&rdata);
        let log = xmlparser::getlog(&rdata);
        let value = attr(&attrs, "value");
        // python parity firehose.py:232-241 getstatus(): ACK/true = success;
        // MISSING "value" attribute = success (python returns True). Empty
        // value="" is an explicit non-ACK and stays a failure.
        let resp = match value {
            None => true,
            Some(v) => v == "ACK" || v == "true",
        };
        if resp {
            FirehoseResponse { resp: true, data: rdata, attrs, log, error: String::new() }
        } else {
            let error = log.join("\n");
            FirehoseResponse { resp: false, data: rdata, attrs, log, error }
        }
    }

    /// Send the configure command and negotiate payload sizes.
    pub fn configure(&mut self) -> Result<()> {
        if self.cfg.sector_size == 0 {
            self.cfg.sector_size = if self.cfg.memory_name.is_empty()
                || self.cfg.memory_name.eq_ignore_ascii_case("emmc")
            { 512 } else { 4096 };
        }
        let mut connectcmd = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" ?><data><configure MemoryName=\"{}\" Verbose=\"0\" \
             AlwaysValidate=\"0\" MaxDigestTableSizeInBytes=\"2048\" \
             MaxPayloadSizeToTargetInBytes=\"{}\" ZLPAwareHost=\"{}\" \
             SkipStorageInit=\"{}\" SkipWrite=\"{}\"",
            self.cfg.memory_name,
            self.cfg.max_payload_size_to_target,
            self.cfg.zlp_aware_host,
            self.cfg.skip_storage_init as u8,
            self.cfg.skip_write as u8,
        );
        if self.cfg.memory_name.eq_ignore_ascii_case("nand") && self.cfg.pages_per_block != 0 {
            connectcmd += &format!(" PAGES_PER_BLOCK=\"{}\"", self.cfg.pages_per_block);
        }
        connectcmd += "/></data>";
        let rsp = self.xmlsend(connectcmd.as_bytes(), false);
        if !rsp.resp {
            // The first configure is often NAKed with the target's real limits
            // (python does the same): adopt them and re-send a REBUILT command.
            if let Some(v) = attr(&rsp.attrs, "MaxPayloadSizeToTargetInBytes") {
                if let Ok(n) = v.parse() {
                    self.cfg.max_payload_size_to_target = n;
                }
            }
            if let Some(v) = attr(&rsp.attrs, "MemoryName") {
                self.cfg.memory_name = v.to_string();
            }
            // Rebuild the configure XML with the adopted values.
            let mut connectcmd2 = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" ?><data><configure MemoryName=\"{}\" Verbose=\"0\"  AlwaysValidate=\"0\" MaxDigestTableSizeInBytes=\"2048\"  MaxPayloadSizeToTargetInBytes=\"{}\" ZLPAwareHost=\"{}\"  SkipStorageInit=\"{}\" SkipWrite=\"{}\"",
                self.cfg.memory_name,
                self.cfg.max_payload_size_to_target,
                self.cfg.zlp_aware_host,
                self.cfg.skip_storage_init as u8,
                self.cfg.skip_write as u8,
            );
            if self.cfg.memory_name.eq_ignore_ascii_case("nand") && self.cfg.pages_per_block != 0 {
                connectcmd2 += &format!(" PAGES_PER_BLOCK=\"{}\"", self.cfg.pages_per_block);
            }
            connectcmd2 += "/></data>";
            let rsp2 = self.xmlsend(connectcmd2.as_bytes(), false);
            if !rsp2.resp {
                if rsp2.error.contains("Not support configure MemoryName eMMC") {
                    println!("[firehose] eMMC not supported by this loader — trying UFS");
                    self.cfg.memory_name = "UFS".into();
                    return self.configure();
                }
                if rsp2.error.contains("payload to target size is too large")
                    && self.cfg.max_payload_size_to_target > 8192
                {
                    self.cfg.max_payload_size_to_target /= 2;
                    return self.configure();
                }
                // python parity (py:1084-1095): sector-size mismatch → adopt
                // the DISK sector size and reconfigure.
                if let Some(newss) = Self::parse_sector_mismatch(&rsp2.error) {
                    println!("[firehose] sector size mismatch — reconfiguring with {newss}");
                    self.cfg.sector_size = newss;
                    return self.configure();
                }
                return Err(anyhow!("configure failed: {}", rsp2.error));
            }
        }
        // python parity (py:1107-1134): only when cmd_nop yields NOTHING does
        // python default to the full generic qc command set. If nop returns
        // logs but no "erase" line, supported_functions stays empty and erase
        // falls back to program-zeros (this loader NAKs real <erase> with
        // "No storage drive number").
        if self.supported_functions.is_empty() {
            match self.cmd_nop() {
                Ok(info) if info.is_empty() => {
                    println!("[firehose] No supported functions detected, configuring qc generic commands");
                    self.supported_functions = [
                        "configure", "program", "firmwarewrite", "patch", "setbootablestoragedrive",
                        "ufs", "emmc", "power", "benchmark", "read", "getstorageinfo",
                        "getcrc16digest", "getsha256digest", "erase", "peek", "poke", "nop", "xml",
                    ]
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
                }
                Ok(info) => {
                    // python parses nop logs for supported-function lines
                    let mut supfunc = false;
                    for line in &info {
                        let low = line.to_lowercase();
                        if supfunc && !low.contains("end of supported functions") {
                            let rs = line.trim().replace('\n', "");
                            if !rs.is_empty() {
                                self.supported_functions.push(rs);
                            }
                        }
                        if low.contains("supported functions") {
                            supfunc = true;
                        }
                    }
                }
                Err(_) => {
                    println!("[firehose] No supported functions detected, configuring qc generic commands");
                    self.supported_functions = [
                        "configure", "program", "firmwarewrite", "patch", "setbootablestoragedrive",
                        "ufs", "emmc", "power", "benchmark", "read", "getstorageinfo",
                        "getcrc16digest", "getsha256digest", "erase", "peek", "poke", "nop", "xml",
                    ]
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
                }
            }
        }
        println!("[firehose] TargetName={}", self.cfg.target_name);
        println!("[firehose] MemoryName={}", self.cfg.memory_name);
        println!("[firehose] Version={}", self.cfg.version);
        // Sector-0 probe is informational only (python continues when it
        // fails; the real GPT read below retries with skipresponse).
        let rsp = self.cmd_read_buffer(0, 1, 1, false)?;
        if !rsp.resp {
            eprintln!("[firehose] Warning: sector-0 probe failed, continuing");
        }
        Ok(())
    }

    pub fn wait_for_data(&mut self) -> Vec<u8> {
        let mut tmp = Vec::new();
        let mut empties = 0;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while find_sub(&tmp, b"response value").is_none() {
            if std::time::Instant::now() > deadline {
                break;
            }
            let res = self.cdc.read(0x10000, 1000).unwrap_or_default();
            if res.is_empty() {
                empties += 1;
                if empties == 4 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            } else {
                empties = 0;
                tmp.extend_from_slice(&res);
            }
        }
        tmp
    }

    pub fn cmd_nop(&mut self) -> Result<Vec<String>> {
        let data = b"<?xml version=\"1.0\" ?><data><nop /></data>";
        // python parity (py:368): cmd_nop uses xmlsend(data, True) — skipresponse
        let rsp = self.xmlsend(data, true);
        let mut info = Vec::new();
        let mut tmp = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if std::time::Instant::now() > deadline {
                break;
            }
            let chunk = self.cdc.read(0x10000, 500).unwrap_or_default();
            if chunk.is_empty() {
                break;
            }
            tmp.extend_from_slice(&chunk);
        }
        if !tmp.is_empty() {
            info = xmlparser::getlog(&tmp);
        }
        if rsp.resp {
            Ok(info)
        } else {
            Err(anyhow!("Nop failed: {}", rsp.error))
        }
    }

    pub fn cmd_reset(&mut self, mode: &str) -> bool {
        let data = format!("<?xml version=\"1.0\" ?><data><power value=\"{mode}\"/></data>");
        let val = self.xmlsend(data.as_bytes(), false);
        if val.resp {
            println!("[firehose] Reset succeeded.");
        } else {
            eprintln!("[firehose:err] Reset failed: {}", val.error);
        }
        val.resp
    }

    /// python parity (py:403-411): cmd_setbootablestoragedrive
    pub fn cmd_setbootablestoragedrive(&mut self, partition_number: u32) -> bool {
        let data = format!(
            "<?xml version=\"1.0\" ?><data>\n<setbootablestoragedrive value=\"{}\" /></data>",
            partition_number
        );
        let val = self.xmlsend(data.as_bytes(), false);
        if val.resp {
            println!("[firehose] Setbootablestoragedrive succeeded.");
            true
        } else {
            eprintln!("[firehose] Setbootablestoragedrive failed: {}", val.error);
            false
        }
    }

    pub fn cmd_read_buffer(
        &mut self,
        physical_partition_number: u32,
        start_sector: u64,
        num_partition_sectors: u64,
        display: bool,
    ) -> Result<FirehoseResponse> {
        if display {
            println!(
                "[firehose] Reading from physical partition {physical_partition_number}, sector {start_sector}, sectors {num_partition_sectors}"
            );
        }
        let mut data = format!(
            "<?xml version=\"1.0\" ?><data><read SECTOR_SIZE_IN_BYTES=\"{}\" num_partition_sectors=\"{}\" \
             physical_partition_number=\"{}\" start_sector=\"{}\"",
            self.cfg.sector_size, num_partition_sectors, physical_partition_number, start_sector
        );
        data += &self.nand_pages_attr();
        data += "/></data>";
        let mut rsp = self.xmlsend(data.as_bytes(), self.skipresponse);
        // python parity (py:736-737): an explicit NAK returns immediately —
        // NO skipresponse retry. The retry exists only for an ABSENT response
        // (get_gpt path), which we detect via resp=false with empty value.
        if !rsp.resp {
            let value = attr(&rsp.attrs, "value").unwrap_or("");
            if value == "NAK" {
                if display {
                    eprintln!("[firehose:err] {}", rsp.error);
                }
                return Ok(rsp);
            }
            if display {
                eprintln!("[firehose:err] {}", rsp.error);
            }
            // absent response: retry once with skipresponse=True (python
            // get_gpt py:783-788 behaviour, user-validated on MSM8916)
            self.skipresponse = true;
            rsp = self.xmlsend(data.as_bytes(), true);
            self.skipresponse = false;
            if !rsp.resp {
                return Ok(rsp);
            }
        }
        let bytestoread = self.cfg.sector_size as usize * num_partition_sectors as usize;
        let mut res_data = Vec::with_capacity(bytestoread);
        // read_until_response may have already pulled RAW sector bytes into
        // rsp.data before the ACK — keep only the raw part (strip "<?xml...).
        {
            let raw = match find_sub(&rsp.data, b"<?xml") {
                Some(idx) => &rsp.data[..idx],
                None => &rsp.data[..],
            };
            res_data.extend_from_slice(raw);
        }
        let mut remaining = bytestoread.saturating_sub(res_data.len());
        while remaining > 0 {
            let want = remaining.min(0x100000);
            let tmp = self.cdc.read(want, 5000).unwrap_or_default();
            if tmp.is_empty() {
                break;
            }
            remaining -= tmp.len();
            res_data.extend_from_slice(&tmp);
        }
        if self.debug {
            if res_data.starts_with(b"<?xml") {
                eprintln!(
                    "[debug] read l{} p{} n{} -> XML RESPONSE ({} bytes): {}",
                    physical_partition_number, start_sector, num_partition_sectors,
                    res_data.len(),
                    String::from_utf8_lossy(&res_data)
                );
            } else {
                eprintln!(
                    "[debug] read l{} p{} n{} -> {} bytes RAW, head: {}",
                    physical_partition_number, start_sector, num_partition_sectors,
                    res_data.len(),
                    res_data.iter().take(24).map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
                );
            }
        }
        let wd = self.wait_for_data();
        let log = xmlparser::getlog(&wd);
        let attrs = xmlparser::getresponse(&wd);
        let value = attr(&attrs, "value").unwrap_or("");
        // NOTE: upstream python (py:759-766) treats an absent "value" as
        // failure, but on THIS device family the raw data path consumes the
        // ACK into the stream and no value ever arrives — treating absence as
        // success was user-validated on the MSM8916 (large dump works). Kept
        // as a deliberate, documented deviation.
        if value.is_empty() || value == "ACK" {
            Ok(FirehoseResponse { resp: true, data: res_data, attrs, log, error: String::new() })
        } else {
            Ok(FirehoseResponse { resp: false, data: res_data, attrs, error: log.join("\n"), log })
        }
    }

    pub fn cmd_read(
        &mut self,
        physical_partition_number: u32,
        start_sector: u64,
        num_partition_sectors: u64,
        filename: &str,
        display: bool,
    ) -> Result<bool> {
        // Streaming variant of python cmd_read: send the <read> command,
        // write raw bytes to disk AS THEY ARRIVE (no giant RAM buffer), then
        // wait for the final ACK. Bounded by an overall deadline so a dead
        // device can never spin the loop (and the USB stack) indefinitely.
        let mut data = format!(
            "<?xml version=\"1.0\" ?><data><read SECTOR_SIZE_IN_BYTES=\"{}\" num_partition_sectors=\"{}\" \
             physical_partition_number=\"{}\" start_sector=\"{}\"",
            self.cfg.sector_size, num_partition_sectors, physical_partition_number, start_sector
        );
        data += &self.nand_pages_attr();
        data += "/>\n</data>";
        let rsp = self.xmlsend(data.as_bytes(), self.skipresponse);
        if !rsp.resp {
            eprintln!("[firehose:err] {}", rsp.error);
            return Ok(false);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        // EXACT python parity (firehose.py cmd_read): the single <read> command
        // above IS the whole transfer — the loader streams num_partition_sectors
        // * sector_size bytes. NEVER issue further <read> commands mid-stream
        // (earlier chunked variant did and the interleaved streams corrupted
        // the dump: different sha256 than python). Just drain the raw stream.
        let mut fdata = std::io::BufWriter::new(std::fs::File::create(filename)?);
        let bytestoread = self.cfg.sector_size as usize * num_partition_sectors as usize;
        let total = bytestoread;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1800);
        let mut got = 0usize;
        while got < total {
            if std::time::Instant::now() > deadline {
                eprintln!("[firehose:err] Read timed out after {} bytes", got);
                return Ok(false);
            }
            // python: maxsize = 5MB for usb (non-serial)
            let want = (total - got).min(5 * 1024 * 1024);
            let tmp = self.cdc.read(want, 10000).unwrap_or_default();
            if tmp.is_empty() {
                eprintln!("[firehose:err] USB read stalled at {}/{} bytes", got, total);
                return Ok(false);
            }
            std::io::Write::write_all(&mut fdata, &tmp)?;
            got += tmp.len();
            if display {
                show_progress("Read", got, total);
            }
        }
        std::io::Write::flush(&mut fdata)?;
        drop(fdata);
        // python: cdc.xmlread=True then wait_for_data → final response (ACK/NAK)
        let wd = self.wait_for_data();
        let log = xmlparser::getlog(&wd);
        let attrs = xmlparser::getresponse(&wd);
        let value = attr(&attrs, "value").unwrap_or("");
        if value != "ACK" {
            eprintln!("[firehose:err] Read failed:");
            for line in &log {
                eprintln!("  {line}");
            }
            return Ok(false);
        }
        Ok(true)
    }

    pub fn cmd_program(
        &mut self,
        physical_partition_number: u32,
        start_sector: u64,
        filename: &str,
        display: bool,
    ) -> Result<bool> {
        let filedata = std::fs::read(filename)?;
        // python parity (firehose.py:473-535): detect QCSparse; when sparse,
        // stream the UNSPARSED bytes (total = sparse.getsize()) instead of the
        // raw file, so sparse system/vendor images flash correctly.
        if filedata.len() >= 28 && u32::from_le_bytes([filedata[0], filedata[1], filedata[2], filedata[3]]) == 0xED26FF3A {
            let mut sp = crate::sparse::QcSparse::readheader(&filedata)
                .map_err(|e| anyhow!("sparse image '{filename}': {e}"))?;
            println!("[firehose] Sparse Format detected. Using unpacked image.");
            let total = sp
                .getsize()
                .map_err(|e| anyhow!("sparse image '{filename}': {e}"))? as usize;
            let ss = self.cfg.sector_size as usize;
            let mut num_partition_sectors = total / ss;
            if total % ss != 0 {
                num_partition_sectors += 1;
            }
            if display {
                println!(
                    "[firehose] Writing to physical partition {physical_partition_number}, sector {start_sector}, sectors {num_partition_sectors}"
                );
            }
            let mut data = format!(
                "<?xml version=\"1.0\" ?><data><program SECTOR_SIZE_IN_BYTES=\"{}\" num_partition_sectors=\"{}\" \
                 physical_partition_number=\"{}\" start_sector=\"{}\"",
                self.cfg.sector_size, num_partition_sectors, physical_partition_number, start_sector
            );
            data += &self.nand_pages_attr();
            data += " /></data>";
            let rsp = self.xmlsend(data.as_bytes(), self.skipresponse);
            if !rsp.resp {
                eprintln!("[firehose:err] {}", rsp.error);
                return Ok(false);
            }
            let maxpayload = self.cfg.max_payload_size_to_target as usize;
            let mut bytestowrite = total;
            while bytestowrite > 0 {
                let wlen = bytestowrite.min(maxpayload);
                let mut wdata = sp
                    .read(wlen)
                    .map_err(|e| anyhow!("sparse image '{filename}': {e}"))?;
                bytestowrite -= wlen;
                if wlen % ss != 0 {
                    let fill = (wlen / ss + 1) * ss;
                    wdata.resize(fill, 0);
                }
                self.cdc.write(&wdata)?;
                let _ = self.cdc.write(b"");
                show_progress("Write", total - bytestowrite, total);
            }
            let wd = self.wait_for_data();
            let log = xmlparser::getlog(&wd);
            let attrs = xmlparser::getresponse(&wd);
            if attr(&attrs, "value").unwrap_or("") != "ACK" {
                eprintln!("[firehose:err] Program failed:");
                for line in &log {
                    eprintln!("  {line}");
                }
                return Ok(false);
            }
            if display {
                show_progress("Write", total, total);
            }
            return Ok(true);
        }
        self.cmd_program_buffer(physical_partition_number, start_sector, &filedata, display)
    }

    pub fn cmd_program_buffer(
        &mut self,
        physical_partition_number: u32,
        start_sector: u64,
        wfdata: &[u8],
        display: bool,
    ) -> Result<bool> {
        let total = wfdata.len();
        let ss = self.cfg.sector_size as usize;
        let mut num_partition_sectors = total / ss;
        if total % ss != 0 {
            num_partition_sectors += 1;
        }
        if display {
            println!(
                "[firehose] Writing to physical partition {physical_partition_number}, sector {start_sector}, sectors {num_partition_sectors}"
            );
        }
        let mut data = format!(
            "<?xml version=\"1.0\" ?><data><program SECTOR_SIZE_IN_BYTES=\"{}\" num_partition_sectors=\"{}\" \
             physical_partition_number=\"{}\" start_sector=\"{}\"",
            self.cfg.sector_size, num_partition_sectors, physical_partition_number, start_sector
        );
        data += &self.nand_pages_attr();
        data += " /></data>";
        let rsp = self.xmlsend(data.as_bytes(), self.skipresponse);
        if !rsp.resp {
            eprintln!("[firehose:err] {}", rsp.error);
            return Ok(false);
        }
        let mut pos = 0usize;
        let maxpayload = self.cfg.max_payload_size_to_target as usize;
        while pos < total {
            let wlen = (total - pos).min(maxpayload);
            let mut wrdata = wfdata[pos..pos + wlen].to_vec();
            pos += wlen;
            if wrdata.len() % ss != 0 {
                let fill = (wrdata.len() / ss + 1) * ss;
                wrdata.resize(fill, 0);
            }
            self.cdc.write(&wrdata)?;
            // Zero-length write (ZLP) as in the original.
            let _ = self.cdc.write(b"");
            show_progress("Write", pos, total);
        }
        let wd = self.wait_for_data();
        let log = xmlparser::getlog(&wd);
        let attrs = xmlparser::getresponse(&wd);
        let value = attr(&attrs, "value").unwrap_or("");
        if value != "ACK" {
            eprintln!("[firehose:err] Program failed:");
            for line in &log {
                eprintln!("  {line}");
            }
            return Ok(false);
        }
        Ok(true)
    }

    pub fn cmd_erase(
        &mut self,
        physical_partition_number: u32,
        start_sector: u64,
        num_partition_sectors: u64,
        display: bool,
    ) -> Result<bool> {
        if display {
            println!(
                "[firehose] Erasing from physical partition {physical_partition_number}, sector {start_sector}, sectors {num_partition_sectors}"
            );
        }
        let has_erase = self.supported_functions.iter().any(|f| f.eq_ignore_ascii_case("erase"));
        if has_erase {
            let mut data = format!(
                "<?xml version=\"1.0\" ?><data><erase SECTOR_SIZE_IN_BYTES=\"{}\" num_partition_sectors=\"{}\" \
                 physical_partition_number=\"{}\" start_sector=\"{}\"",
                self.cfg.sector_size, num_partition_sectors, physical_partition_number, start_sector
            );
            data += &self.nand_pages_attr();
            data += " /></data>";
            let rsp = self.xmlsend(data.as_bytes(), self.skipresponse);
            if rsp.resp {
                return Ok(true);
            }
            // Loader refused the native <erase> (e.g. "No storage drive
            // number" on fhprg_peek loaders). Python's no-erase path is
            // program-zeros; fall back to it instead of failing.
            eprintln!(
                "[firehose] Native <erase> refused ({}), falling back to program-zeros erase",
                rsp.error
            );
            self.supported_functions.retain(|f| !f.eq_ignore_ascii_case("erase"));
        }
        let cmd = "program";
        let mut data = format!(
            "<?xml version=\"1.0\" ?><data><{cmd} SECTOR_SIZE_IN_BYTES=\"{}\" num_partition_sectors=\"{}\" \
             physical_partition_number=\"{}\" start_sector=\"{}\"",
            self.cfg.sector_size, num_partition_sectors, physical_partition_number, start_sector
        );
        data += &self.nand_pages_attr();
        data += " /></data>";
        let rsp = self.xmlsend(data.as_bytes(), self.skipresponse);
        if !rsp.resp {
            eprintln!("[firehose:err] {}", rsp.error);
            return Ok(false);
        }
        // Write zeros over the range (program-based erase).
        let empty = vec![0u8; self.cfg.max_payload_size_to_target as usize];
        let ss = self.cfg.sector_size as usize;
        let mut bytestowrite = ss * num_partition_sectors as usize;
        let total = bytestowrite;
        while bytestowrite > 0 {
            let wlen = bytestowrite.min(self.cfg.max_payload_size_to_target as usize);
            self.cdc.write(&empty[..wlen])?;
            self.cdc.write(b"")?;
            bytestowrite -= wlen;
            show_progress("Erase", total - bytestowrite, total);
        }
        let wd = self.wait_for_data();
        let log = xmlparser::getlog(&wd);
        let attrs = xmlparser::getresponse(&wd);
        Ok(attr(&attrs, "value").unwrap_or("") == "ACK" || {
            for line in &log {
                eprintln!("  {line}");
            }
            false
        })
    }

    fn nand_pages_attr(&self) -> String {
        if self.cfg.memory_name.eq_ignore_ascii_case("nand") && self.cfg.pages_per_block != 0 {
            format!(" PAGES_PER_BLOCK=\"{}\"", self.cfg.pages_per_block)
        } else {
            String::new()
        }
    }

    /// Read the GPT from the given LUN and parse it.
    pub fn get_gpt(
        &mut self,
        lun: u32,
        sector_size_hint: Option<u32>,
    ) -> Result<Option<(Vec<u8>, crate::gpt::Gpt)>> {
        let ss = sector_size_hint.unwrap_or(self.cfg.sector_size);
        let rsp = self.cmd_read_buffer(lun, 0, 1, false)?;
        if !rsp.resp {
            return Err(anyhow!("Failed reading sector 0 on lun {lun}"));
        }
        let mut data = rsp.data.clone();
        let rsp2 = self.cmd_read_buffer(lun, 1, 1, false)?;
        data.extend_from_slice(&rsp2.data);
        // Nand partition table magic check (0x844bdcd1 header at sector 0).
        if data.len() >= 4 && u32::from_le_bytes(data[0..4].try_into().unwrap()) == 0x844bdcd1 {
            println!("[firehose] Nand storage detected — use 'rs' for raw sector access.");
            return Ok(None);
        }
        let mut guid_gpt = crate::gpt::Gpt::new();
        if self.debug && data.len() > ss as usize {
            eprintln!(
                "[debug] gpt total {} bytes, hdr16@ss: {}",
                data.len(),
                data[ss as usize..(ss as usize + 16).min(data.len())]
                    .iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
            );
        }
        if let Some(hdr) = crate::gpt::Gpt::parseheader(&data, ss as usize) {
            if hdr.num_part_entries > 0 && hdr.part_entry_size > 0 {
                let part_table_size = hdr.num_part_entries as u64 * hdr.part_entry_size as u64;
                let mut sectors = part_table_size / ss as u64;
                if part_table_size % ss as u64 != 0 {
                    sectors += 1;
                }
                let sectors = sectors.clamp(1, 64);
                let start_lba = if hdr.part_entry_start_lba != 0 { hdr.part_entry_start_lba } else { 2 };
                let rsp3 = self.cmd_read_buffer(lun, start_lba, sectors, false)?;
                data.extend_from_slice(&rsp3.data);
                if guid_gpt.parse(&data, ss as usize) {
                    return Ok(Some((data, guid_gpt)));
                }
            }
        }
        Ok(None)
    }

    /// Parse storage info from a getstorageinfo response and adapt sector size / luns.
    pub fn cmd_getstorageinfo(&mut self) -> Result<()> {
        let data = b"<?xml version=\"1.0\" ?><data><getstorageinfo physical_partition_number=\"0\"/></data>";
        let rsp = self.xmlsend(data, false);
        let mut info = Vec::new();
        if !rsp.data.is_empty() {
            info.extend(rsp.log.clone());
            // Some loaders emit storage_info JSON inside log lines.
            for line in &rsp.log {
                println!("[storageinfo] {line}");
                if line.contains("UFS Erase Block Size") {
                    if let Some(v) = extract_hex(line) {
                        if v > 0 {
                            self.cfg.sector_size = 4096;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// python parity (py:1672-1749): cmd_peek — dump memory via the loader's
    /// peek command. Returns bytes; writes to `filename` when non-empty.
    pub fn cmd_peek(&mut self, address: u64, size_in_bytes: u32, filename: &str, info: bool) -> Result<Vec<u8>> {
        if info {
            println!("[firehose] Peek: Address({address:#x}),Size({size_in_bytes:#x})");
        }
        let data = format!(
            "<?xml version=\"1.0\" ?><data><peek address64=\"{}\" size_in_bytes=\"{}\" /></data>\n",
            address, size_in_bytes
        );
        let _ = self.cdc.write(&data.as_bytes()[..data.len().min(self.cfg.max_xml_size as usize)]);
        let mut addrinfo = self.cdc.read(0x10000, 1000).unwrap_or_default();
        // python retries with hex-encoded attribute names when the loader
        // echoes the unknown-cased fields back.
        if contains_any(&addrinfo, &[b"SizeInBytes", b"Invalid parameters"]) {
            let mut tmp = Vec::new();
            for _ in 0..100 {
                let c = self.cdc.read(0x10000, 1000).unwrap_or_default();
                if c.is_empty() || contains_any(&c, &[b"NAK", b"ACK"]) {
                    break;
                }
                tmp.extend_from_slice(&c);
            }
            let data = format!(
                "<?xml version=\"1.0\" ?><data><peek address64=\"{:#x}\" SizeInBytes=\"{:#x}\" /></data>",
                address, size_in_bytes
            );
            let _ = self.cdc.write(&data.as_bytes()[..data.len().min(self.cfg.max_xml_size as usize)]);
            addrinfo = self.cdc.read(0x10000, 1000).unwrap_or_default();
            if (contains_any(&addrinfo, &[b"<response"]) && contains_any(&addrinfo, &[b"NAK"]))
                || contains_any(&addrinfo, &[b"Invalid parameters"])
            {
                anyhow::bail!("Peek failed: {}", String::from_utf8_lossy(&addrinfo));
            }
        }
        if contains_any(&addrinfo, &[b"address"]) && contains_any(&addrinfo, &[b"can't", b"can\\'t"]) {
            // python parity py:1721-1725: drain until NAK/ACK before failing,
            // so the host/target stream stays in sync for the next command.
            let mut tmp: Vec<u8> = Vec::new();
            for _ in 0..100 {
                let c = self.cdc.read(0x10000, 1000).unwrap_or_default();
                if c.is_empty() || contains_any(&c, &[b"NAK", b"ACK"]) {
                    break;
                }
                tmp.extend_from_slice(&c);
            }
            anyhow::bail!("Peek failed: {}", String::from_utf8_lossy(&addrinfo));
        }
        let mut wf = match filename {
            "" => None,
            f => Some(std::io::BufWriter::new(std::fs::File::create(f)?)),
        };
        let mut out: Vec<u8> = Vec::new();
        let mut dataread = 0usize;
        let mut tmp_last: Vec<u8> = Vec::new();
        loop {
            let mut received = self.cdc.read(0x10000, 1000).unwrap_or_default();
            if received.is_empty() {
                break;
            }
            // accumulate until </data>
            let mut tmp = received.clone();
            while !ends_with(&tmp, b"</data>") {
                let c = self.cdc.read(0x10000, 1000).unwrap_or_default();
                if c.is_empty() {
                    break;
                }
                tmp.extend_from_slice(&c);
                received.extend_from_slice(&c);
            }
            tmp_last = tmp.clone();
            if contains_any(&tmp, &[b"<response", b"ERROR"]) {
                break;
            }
            for logline in xmlparser::getlog(&tmp) {
                let rdata: String = logline.chars().filter(|c| *c != ' ').collect();
                let rdata = rdata.replace("0x", "");
                match decode_hex(rdata.trim()) {
                    Ok(b) => {
                        dataread += b.len();
                        if let Some(w) = &mut wf {
                            use std::io::Write;
                            w.write_all(&b)?;
                        } else {
                            out.extend_from_slice(&b);
                        }
                    }
                    Err(_) => {
                        eprintln!("[firehose:err] Peek: bad hex log line: {logline}");
                        anyhow::bail!("Peek: bad hex log line");
                    }
                }
            }
        }
        if !filename.is_empty() {
            // python parity py:1747-1757: verify the final ACK; without it the
            // peek-to-file is a failure even if bytes arrived.
            let acked = contains_any(&tmp_last, &[b"<response"]) && contains_any(&tmp_last, &[b"ACK"]);
            if acked || tmp_last.is_empty() {
                if tmp_last.is_empty() {
                    println!("[firehose] Warning: {dataread} bytes received, but expecting {size_in_bytes}!");
                }
                if info {
                    println!("[firehose] Bytes from {address:#x}, bytes read {dataread:#x}, written to {filename}.");
                }
            } else {
                anyhow::bail!("Peek failed: {}", String::from_utf8_lossy(&addrinfo));
            }
        }
        Ok(out)
    }

    /// python parity (py:1592-1670): cmd_poke — write bytes to memory via the
    /// loader's poke command, maxsize=8 bytes per command.
    pub fn cmd_poke(&mut self, address: u64, wfdata: &[u8], filename: &str, info: bool) -> Result<bool> {
        let size_in_bytes = if !filename.is_empty() {
            std::fs::read(filename)?
        } else {
            wfdata.to_vec()
        };
        let data = &size_in_bytes;
        let size = data.len();
        if info {
            println!("[firehose] Poke: Address({address:#x}),Size({size:#x})");
        }
        let mut maxsize = 8usize;
        let mut lengthtowrite = size;
        if lengthtowrite < maxsize {
            maxsize = lengthtowrite;
        }
        let mut pos = 0usize;
        while lengthtowrite > 0 {
            let content: u128 = {
                let mut c: u128 = 0;
                for i in 0..maxsize {
                    c = (c << 8) + data[pos + maxsize - i - 1] as u128;
                }
                c
            };
            let xdata = format!(
                "<?xml version=\"1.0\" ?><data><poke address64=\"{}\" size_in_bytes=\"{}\" value64=\"{:#x}\" /></data>\n",
                address + pos as u64,
                maxsize,
                content
            );
            let _ = self.cdc.write(&xdata.as_bytes()[..xdata.len().min(self.cfg.max_xml_size as usize)]);
            let addrinfo = self.cdc.read(0x10000, 1000).unwrap_or_default();
            if contains_any(&addrinfo, &[b"SizeInBytes", b"Invalid parameters"]) {
                let xdata = format!(
                    "<?xml version=\"1.0\" ?><data><poke address64=\"{}\" SizeInBytes=\"{}\" value64=\"{:#x}\" /></data>\n",
                    address + pos as u64,
                    maxsize,
                    content
                );
                let _ = self.cdc.write(&xdata.as_bytes()[..xdata.len().min(self.cfg.max_xml_size as usize)]);
                let addrinfo = self.cdc.read(0x10000, 1000).unwrap_or_default();
                if contains_any(&addrinfo, &[b"<response"]) && contains_any(&addrinfo, &[b"NAK"]) {
                    eprintln!("[firehose:err] Poke failed: {}", String::from_utf8_lossy(&addrinfo));
                    return Ok(false);
                }
            }
            if contains_any(&addrinfo, &[b"address"]) && contains_any(&addrinfo, &[b"can't"]) {
                // python parity py:1649-1654: drain until NAK/ACK before failing.
                let mut drain: Vec<u8> = Vec::new();
                for _ in 0..100 {
                    let c = self.cdc.read(0x10000, 1000).unwrap_or_default();
                    if c.is_empty() || contains_any(&c, &[b"NAK", b"ACK"]) {
                        break;
                    }
                    drain.extend_from_slice(&c);
                }
                eprintln!("[firehose:err] Poke failed: {}", String::from_utf8_lossy(&addrinfo));
                return Ok(false);
            }
            let addrinfo = self.cdc.read(0x10000, 1000).unwrap_or_default();
            if contains_any(&addrinfo, &[b"<response"]) && contains_any(&addrinfo, &[b"NAK"]) {
                eprintln!("[firehose:err] Poke failed: {}", String::from_utf8_lossy(&addrinfo));
                return Ok(false);
            }
            pos += maxsize;
            lengthtowrite -= maxsize;
            if lengthtowrite < maxsize {
                maxsize = lengthtowrite;
            }
        }
        if info {
            println!("[firehose] Done writing.");
        }
        Ok(true)
    }

    /// python parity (py:413-425): cmd_send — generic firehose command.
    pub fn cmd_send(&mut self, content: &str) -> Result<String> {
        let data = format!("<?xml version=\"1.0\" ?><data>\n<{content} /></data>");
        let val = self.xmlsend(data.as_bytes(), false);
        if val.resp {
            Ok(String::from_utf8_lossy(&val.data).to_string())
        } else {
            eprintln!("[firehose:err] {content} failed.");
            eprintln!("[firehose:err] {}", val.error);
            Ok(val.error)
        }
    }

    /// python parity (py:355-364): cmd_xml — send an xml file.
    pub fn cmd_xml(&mut self, filename: &str) -> Result<String> {
        let data = std::fs::read(filename)?;
        let val = self.xmlsend(&data, false);
        if val.resp {
            println!("[firehose] Command succeeded.{}", String::from_utf8_lossy(&val.data));
            Ok(String::from_utf8_lossy(&val.data).to_string())
        } else {
            eprintln!("[firehose:err] Command failed:{}", val.error);
            Ok(val.error)
        }
    }

    /// python parity (py:1768-1780): cmd_rawxml — send a raw xml string.
    pub fn cmd_rawxml(&mut self, data: &str) -> Result<String> {
        let val = self.xmlsend(data.as_bytes(), false);
        if val.resp {
            println!("[firehose] {data} succeeded.");
            Ok(String::from_utf8_lossy(&val.data).to_string())
        } else {
            eprintln!("[firehose:err] {data} failed.");
            eprintln!("[firehose:err] {}", val.error);
            anyhow::bail!("rawxml failed");
        }
    }

    pub fn getluns(&self, lun_arg: Option<u32>) -> Vec<u32> {
        if let Some(l) = lun_arg {
            return vec![l];
        }
        if self.cfg.memory_name.eq_ignore_ascii_case("ufs") {
            (0..self.cfg.max_lun).collect()
        } else {
            vec![0]
        }
    }
}

fn extract_hex(line: &str) -> Option<u32> {
    let idx = line.find("0x")?;
    let rest = &line[idx + 2..];
    let end = rest
        .find(|c: char| !c.is_ascii_hexdigit())
        .unwrap_or(rest.len());
    u32::from_str_radix(&rest[..end], 16).ok()
}

pub fn find_sub(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > hay.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

pub fn show_progress(prefix: &str, pos: usize, total: usize) {
    if total == 0 {
        return;
    }
    let pct = (pos as f64 / total as f64 * 100.0).min(100.0);
    let filled = (pct / 2.0) as usize;
    let bar = "=".repeat(filled) + &" ".repeat(50 - filled);
    print!("\r{prefix} Progress: [{bar}] {:.1}% complete", pct);
    use std::io::Write;
    let _ = std::io::stdout().flush();
    if pct >= 100.0 {
        println!();
    }
}
