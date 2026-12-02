//! termux-edl-rs: Rust rewrite of the termux-edl branch of bkerler/edl
//! (Qualcomm Sahara / Firehose EDL client) for Android/Termux, Linux arm64/armv7.
//! GPLv3 — derived from B.Kerler's edl (https://github.com/bkerler/edl).


use anyhow::{anyhow, Result};
use termux_edl_rs::{firehose, gpt, loader_db, qfil, sahara, transport};
use clap::Parser as ClapParser;
use transport::{SerialTransport, TermuxTransport, Transport, UsbTransport};

/// Qualcomm Sahara / Firehose EDL Client (Rust) V1.0
#[derive(ClapParser, Debug)]
#[command(version, about, long_about = None, disable_help_subcommand = true)]
struct Args {
    /// Show the partition table
    #[arg(long)]
    printgpt: bool,
    /// Save gpt table to given directory
    #[arg(long)]
    gpt: Option<String>,
    /// Write rawprogram[lun].xml alongside gpt dumps (with --gpt / --rl)
    #[arg(long)]
    genxml: bool,
    /// Skip partitions matching names (comma separated, with --rl)
    #[arg(long)]
    skip: Option<String>,
    /// Read flash to filename (supports comma lists: r boot_a,boot_b a.img,b.img)
    #[arg(long, num_args = 2)]
    r: Option<Vec<String>>,
    /// Read all partitions from flash to a directory
    #[arg(long)]
    rl: Option<String>,
    /// Read whole flash to file
    #[arg(long)]
    rf: Option<String>,
    /// Read sectors: <start_sector> <sectors> <filename>
    #[arg(long, num_args = 3)]
    rs: Option<Vec<String>>,
    /// Write filename to partition: <partitionname> <filename>
    #[arg(long, num_args = 2)]
    w: Option<Vec<String>>,
    /// Write all files from directory to flash
    #[arg(long)]
    wl: Option<String>,
    /// Write whole filename to flash
    #[arg(long)]
    wf: Option<String>,
    /// Write filename to flash at start_sector: <start_sector> <filename>
    #[arg(long, num_args = 2)]
    ws: Option<Vec<String>>,
    /// Erase partition
    #[arg(long)]
    e: Option<String>,
    /// Erase sectors: <start_sector> <sectors>
    #[arg(long, num_args = 2)]
    es: Option<Vec<String>>,
    /// Erase sector count from partition: <partitionname> <sectors>
    #[arg(long, num_args = 2)]
    ep: Option<Vec<String>>,
    /// QFIL raw programming: <rawprogram[,rawprogram2...]> <patch[,patch2...]> <imagedir>
    #[arg(long, num_args = 3)]
    qfil: Option<Vec<String>>,
    /// Read crypto footer
    #[arg(long)]
    footer: Option<String>,
    /// Dump memory: <offset> <length> <filename>
    #[arg(long, num_args = 3)]
    peek: Option<Vec<String>>,
    /// Dump memory as hex string: <offset> <length>
    #[arg(long, num_args = 2)]
    peekhex: Option<Vec<String>>,
    /// Dump DWORD at offset
    #[arg(long)]
    peekdword: Option<String>,
    /// Dump QWORD at offset
    #[arg(long)]
    peekqword: Option<String>,
    /// Dump memory table
    #[arg(long)]
    memtbl: Option<String>,
    /// Write filename to memory at offset: <offset> <filename>
    #[arg(long, num_args = 2)]
    poke: Option<Vec<String>>,
    /// Write hex string at offset: <offset> <hexstring>
    #[arg(long, num_args = 2)]
    pokehex: Option<Vec<String>>,
    /// Write DWORD to memory: <offset> <data>
    #[arg(long, num_args = 2)]
    pokedword: Option<Vec<String>>,
    /// Write QWORD to memory: <offset> <data>
    #[arg(long, num_args = 2)]
    pokeqword: Option<Vec<String>>,
    /// Copy memory: <srcoffset> <size> (python memcpy takes dst,size? -> srcoffset,size then copies to... python: memcpy srcoffset size dstoffset)
    #[arg(long, num_args = 3)]
    memcpy: Option<Vec<String>>,
    /// Send firehose command
    #[arg(long)]
    send: Option<String>,
    /// Send firehose xml file
    #[arg(long)]
    xml: Option<String>,
    /// Send firehose xml raw string
    #[arg(long)]
    rawxml: Option<String>,
    /// Send firehose nop
    #[arg(long)]
    nop: bool,
    /// Send firehose reset command (reset|off|edl)
    #[arg(long)]
    reset: Option<Option<String>>,
    /// Resetmode for reset (poweroff, reset, edl, etc.) — python --resetmode
    #[arg(long)]
    resetmode: Option<String>,
    /// Print secureboot fields
    #[arg(long)]
    secureboot: bool,
    /// Dump primary bootloader
    #[arg(long)]
    pbl: Option<String>,
    /// Dump QFPROM fuses
    #[arg(long)]
    qfp: Option<String>,
    /// Print storage info
    #[arg(long)]
    getstorageinfo: bool,
    /// Change bootable storage drive to lun number
    #[arg(long)]
    setbootablestoragedrive: Option<u32>,
    /// Get active A/B slot
    #[arg(long)]
    getactiveslot: bool,
    /// Set active A/B slot (a|b)
    #[arg(long)]
    setactiveslot: Option<String>,
    /// Enable verbose mode
    #[arg(long)]
    debugmode: bool,
    /// Use specific EDL loader, disable autodetection
    #[arg(long)]
    loader: Option<String>,
    /// Set usb vendor id used for EDL (hex like 05c6 or 0x05c6, decimal ok)
    #[arg(long, default_value = "ffff")]
    vid: String,
    /// Set usb product id used for EDL (hex like 9008 or 0x9008, decimal ok)
    #[arg(long, default_value = "ffff")]
    pid: String,
    /// Set lun to read/write from (UFS only)
    #[arg(long)]
    lun: Option<u32>,
    /// Set memory type (NAND, eMMC, UFS, spinor)
    #[arg(long)]
    memory: Option<String>,
    /// Set default sector size
    #[arg(long)]
    sectorsize: Option<u32>,
    /// Set NAND pages per block (firehose configure attribute)
    #[arg(long)]
    pagesperblock: Option<u32>,
    /// Do not allow any writes to flash (simulate only)
    #[arg(long)]
    skipwrite: bool,
    /// Do not expect a response from phone on read/write
    #[arg(long)]
    skipresponse: bool,
    /// Skip storage initialisation
    #[arg(long)]
    skipstorageinit: bool,
    /// Use serial port (port autodetection)
    #[arg(long)]
    serial: bool,
    /// Set serial port name (e.g. /dev/ttyUSB0)
    #[arg(long)]
    portname: Option<String>,
    /// Set the maximum payload for EDL
    #[arg(long, default_value_t = 0x100000)]
    maxpayload: u32,
    /// Set the device model value (passed through, rarely needed)
    #[arg(long)]
    devicemodel: Option<String>,
    /// Dump memory (0x900E mode) — requires streaming-mode device
    #[arg(long)]
    memorydump: bool,
    /// Run tcp/ip server — not implemented in this port
    #[arg(long)]
    server: bool,
    /// Enable submodules (e.g. oemunlock) — not implemented in this port
    #[arg(long, num_args = 2)]
    modules: Option<Vec<String>>,
    /// UFS provision — not implemented in this port
    #[arg(long)]
    provision: Option<String>,
    /// List connected EDL devices and exit
    #[arg(long)]
    list: bool,
}

impl Args {
    fn memorydump_requested(&self) -> bool {
        self.memorydump
    }
    fn server_requested(&self) -> bool {
        self.server
    }
    fn modules_requested(&self) -> bool {
        self.modules.is_some()
    }
}

/// Commands that python accepts as the FIRST positional word ("edl printgpt").
/// Maps command word -> (long flag, number of positional values it consumes).
const COMMAND_TABLE: &[(&str, &str, usize)] = &[
    ("printgpt", "--printgpt", 0),
    ("gpt", "--gpt", 1),
    ("r", "--r", 2),
    ("rl", "--rl", 1),
    ("rf", "--rf", 1),
    ("rs", "--rs", 3),
    ("w", "--w", 2),
    ("wl", "--wl", 1),
    ("wf", "--wf", 1),
    ("ws", "--ws", 2),
    ("e", "--e", 1),
    ("es", "--es", 2),
    ("ep", "--ep", 2),
    ("qfil", "--qfil", 3),
    ("footer", "--footer", 1),
    ("peek", "--peek", 3),
    ("peekhex", "--peekhex", 2),
    ("peekdword", "--peekdword", 1),
    ("peekqword", "--peekqword", 1),
    ("memtbl", "--memtbl", 1),
    ("poke", "--poke", 2),
    ("pokehex", "--pokehex", 2),
    ("pokedword", "--pokedword", 2),
    ("pokeqword", "--pokeqword", 2),
    ("memcpy", "--memcpy", 3),
    ("secureboot", "--secureboot", 0),
    ("pbl", "--pbl", 1),
    ("qfp", "--qfp", 1),
    ("getstorageinfo", "--getstorageinfo", 0),
    ("setbootablestoragedrive", "--setbootablestoragedrive", 1),
    ("getactiveslot", "--getactiveslot", 0),
    ("setactiveslot", "--setactiveslot", 1),
    ("send", "--send", 1),
    ("xml", "--xml", 1),
    ("rawxml", "--rawxml", 1),
    ("reset", "--reset", 0),
    ("nop", "--nop", 0),
    ("memorydump", "--memorydump", 0),
    ("server", "--server", 0),
    ("modules", "--modules", 2),
    ("provision", "--provision", 1),
];

/// Convert python-style argv ("edl printgpt", "edl w boot boot.img") into
/// clap-style flags ("edl --printgpt", "edl --w boot boot.img"). Options like
/// --memory=ufs / --lun=4 are already valid clap syntax.
fn translate_python_style(argv: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(argv.len() + 2);
    let mut it = argv.into_iter().peekable();
    while let Some(a) = it.next() {
        if !a.starts_with('-') {
            if let Some((_, flag, nvals)) = COMMAND_TABLE.iter().find(|(cmd, _, _)| *cmd == a) {
                out.push(flag.to_string());
                for _ in 0..*nvals {
                    if let Some(v) = it.next() {
                        out.push(v);
                    }
                }
                continue;
            }
            eprintln!("Unknown/Missing command, a command is required. Try --help.");
            std::process::exit(1);
        }
        out.push(a);
    }
    out
}

fn main() -> Result<()> {
    // parse_from expects argv WITH the program name as item 0.
    let mut argv: Vec<String> = vec!["edl-rs".to_string()];
    argv.extend(translate_python_style(std::env::args().skip(1).collect()));
    let args = Args::parse_from(argv);
    println!("Qualcomm Sahara / Firehose EDL Client (Rust) V1.0 (c) B.Kerler 2018-2025, rust port Mala980.");

    if args.list && on_termux() {
        let nodes = TermuxTransport::list_nodes();
        if nodes.is_empty() {
            println!("No EDL devices found.");
        }
        for node in &nodes {
            if let Ok(mut t) = TermuxTransport::connect_node(node) {
                if let Ok(d) = t.device_descriptor() {
                    println!("EDL device candidate {node}: {:04x}:{:04x}", d.vendor_id(), d.product_id());
                }
                t.close();
            } else {
                println!("{node} (no access — run termux-usb to grant)");
            }
        }
        std::process::exit(0);
    }
    if args.list {
        let devs = UsbTransport::list_devices();
        if devs.is_empty() {
            println!("No EDL devices found.");
        } else {
            for (vid, pid) in devs {
                println!("EDL device: {vid:04x}:{pid:04x}");
            }
        }
        return Ok(());
    }

    let has_cmd = args.printgpt
        || args.gpt.is_some()
        || args.r.is_some()
        || args.rl.is_some()
        || args.rf.is_some()
        || args.rs.is_some()
        || args.w.is_some()
        || args.wl.is_some()
        || args.wf.is_some()
        || args.ws.is_some()
        || args.e.is_some()
        || args.es.is_some()
        || args.ep.is_some()
        || args.qfil.is_some()
        || args.footer.is_some()
        || args.peek.is_some()
        || args.peekhex.is_some()
        || args.peekdword.is_some()
        || args.peekqword.is_some()
        || args.memtbl.is_some()
        || args.poke.is_some()
        || args.pokehex.is_some()
        || args.pokedword.is_some()
        || args.pokeqword.is_some()
        || args.memcpy.is_some()
        || args.send.is_some()
        || args.xml.is_some()
        || args.rawxml.is_some()
        || args.nop
        || args.reset.is_some()
        || args.resetmode.is_some()
        || args.secureboot
        || args.pbl.is_some()
        || args.qfp.is_some()
        || args.getstorageinfo
        || args.setbootablestoragedrive.is_some()
        || args.getactiveslot
        || args.setactiveslot.is_some()
        || args.memorydump_requested()
        || args.server_requested()
        || args.modules_requested()
        || args.provision.is_some();
    if !has_cmd {
        eprintln!("No command given. Use --help for usage.");
        std::process::exit(1);
    }

    run(args)
}

fn open_transport(args: &Args) -> Result<Box<dyn Transport>> {
    if args.serial || args.portname.is_some() {
        let path = match &args.portname {
            Some(p) => p.clone(),
            None => SerialTransport::available_ports()
                .first()
                .cloned()
                .ok_or_else(|| anyhow!("No serial ports detected"))?,
        };
        println!("[edl] Using serial port {path}");
        return Ok(Box::new(SerialTransport::open(&path)?));
    }
    if on_termux() {
        // Termux: must use termux-usb fd passing. Find the matching node by
        // opening each candidate and comparing VID/PID (like python _try_device).
        let (vid, pid) = resolve_vid_pid(args);
        // After a clean-exit power-reset the target re-boots into fresh EDL
        // mode (re-enumerating under a NEW node); it needs a few seconds to
        // become ready, so retry detection for up to ~15 s.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
        let nodes = TermuxTransport::list_nodes();
        for node in &nodes {
            match TermuxTransport::connect_node(node) {
                Ok(mut t) => {
                    // Check identity: read descriptor via the wrapped handle.
                    if let Ok(desc) = t.device_descriptor() {
                        if desc.vendor_id() == vid && desc.product_id() == pid {
                            println!("Detected EDL device {vid:04x}:{pid:04x} at {node}");
                            return Ok(Box::new(t));
                        }
                    }
                    // Not a match; close and continue.
                    t.close();
                }
                Err(e) => eprintln!("[LIB] {node}: {e}"),
            }
        }
        if std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(800));
            continue; // target may still be re-booting into EDL after power-reset
        }
        anyhow::bail!("No EDL device {vid:04x}:{pid:04x} found via termux-usb. Grant USB permission and replug.");
        }
    }
    Ok(Box::new(UsbTransport::new()))
}

/// True when running inside Termux (Android).
fn on_termux() -> bool {
    std::env::var("TERMUX_VERSION").is_ok()
        || std::env::var("PREFIX").map(|p| p.contains("com.termux")).unwrap_or(false)
        || std::path::Path::new("/data/data/com.termux").exists()
}

/// Expose device_descriptor() on TermuxTransport for identity check.
trait DeviceDescriptor {
    fn device_descriptor(&self) -> Result<rusb::DeviceDescriptor>;
}

fn parse_vid_pid_hex(s: &str) -> Result<u16> {
    let t = s.trim().trim_start_matches("0x").trim_start_matches("0X");
    // python does int(x, 16) — always hex, so "05c6" is hex.
    u16::from_str_radix(t, 16).map_err(|e| anyhow!("invalid hex id '{s}': {e}"))
}

fn resolve_vid_pid(args: &Args) -> (u16, u16) {
    let vid = parse_vid_pid_hex(&args.vid).unwrap_or(0xFFFF);
    let pid = parse_vid_pid_hex(&args.pid).unwrap_or(0xFFFF);
    if vid != 0xFFFF && pid != 0xFFFF {
        return (vid, pid);
    }
    let devs = UsbTransport::list_devices();
    if let Some(&d) = devs.first() {
        return d;
    }
    // Fall back to the canonical Qualcomm EDL id.
    (0x05c6, 0x9008)
}

fn dispatch<'a>(
    fh: &mut crate::firehose::Firehose<'a>,
    args: &Args,
    luns: &[u32],
    ss: u32,
) -> Result<()> {
    
        if args.nop {
            fh.cmd_nop()?;
            return Ok(());
        }
    
        if args.getstorageinfo {
            fh.cmd_getstorageinfo()?;
            return Ok(());
        }
    
        if args.resetmode.is_some() || args.reset.is_some() {
            // python parity firehose_client.py:629-631: `reset --resetmode=<mode>`;
            // `reset` alone defaults to "reset".
            let mode = args
                .resetmode
                .clone()
                .or_else(|| args.reset.clone().flatten())
                .unwrap_or_else(|| "reset".into());
            fh.cmd_reset(&mode);
            return Ok(());
        }
    
        if args.printgpt {
            for lun in luns {
                match fh.get_gpt(*lun, Some(ss))? {
                    Some((_, g)) => {
                        println!("\nParsing Lun {lun}:");
                        println!("{}", g.tostring());
                    }
                    None => eprintln!("Couldn't parse GPT on lun {lun}"),
                }
            }
            return Ok(());
        }
    
        if let Some(dir) = &args.gpt {
            std::fs::create_dir_all(dir)?;
            for lun in luns {
                if let Some((data, g)) = fh.get_gpt(*lun, Some(ss))? {
                    std::fs::write(format!("{dir}/gpt_main{lun}.bin"), &data)?;
                    println!("Dumped GPT from Lun {lun} to {dir}/gpt_main{lun}.bin");
                    let backup = data[ss as usize * 2..].to_vec();
                    std::fs::write(format!("{dir}/gpt_backup{lun}.bin"), backup)?;
                    if args.genxml {
                        g.generate_rawprogram(*lun, ss as usize, dir)?;
                    }
                } else {
                    eprintln!("Couldn't fetch GPT on lun {lun}");
                }
            }
            return Ok(());
        }
    
        if let Some(parts) = &args.r {
            let (partitionname, filename) = (parts[0].clone(), parts[1].clone());
            let parts_list: Vec<&str> = partitionname.split(',').collect();
            let files: Vec<&str> = filename.split(',').collect();
            if parts_list.len() != files.len() {
                return Err(anyhow!("You need to give as many filenames as given partitions."));
            }
            for (i, partition) in parts_list.iter().enumerate() {
                if *partition == "gpt" {
                    for lun in luns {
                        let out = format!("{}.lun{lun}", files[i]);
                        fh.cmd_read(*lun, 0, 32, &out, true)?;
                    }
                    continue;
                }
                let mut done = false;
                for lun in luns {
                    if let Some((_, g)) = fh.get_gpt(*lun, Some(ss))? {
                        if let Some(p) = g.partentries.get(partition.to_lowercase().as_str())
                            .or_else(|| g.partentries.get(partition as &str))
                        {
                            if fh.cmd_read(*lun, p.sector, p.sectors, files[i], true)? {
                                done = true;
                            }
                            break;
                        }
                    }
                }
                if !done {
                    eprintln!("Error: Couldn't detect partition: {partition}");
                }
            }
            return Ok(());
        }
    
        if let Some(dir) = &args.rl {
            std::fs::create_dir_all(dir)?;
            // python parity (firehose_client.py:281-288): --skip=part1,part2
            let skip: Vec<String> = args
                .skip
                .as_ref()
                .map(|s| s.split(',').map(|x| x.to_string()).collect())
                .unwrap_or_default();
            for lun in luns {
                let storedir = if luns.len() > 1 {
                    let d = format!("{dir}/lun{lun}");
                    std::fs::create_dir_all(&d)?;
                    d
                } else {
                    dir.clone()
                };
                if let Some((data, g)) = fh.get_gpt(*lun, Some(ss))? {
                    std::fs::write(format!("{storedir}/gpt_main{lun}.bin"), &data)?;
                    // python also writes gpt_backup{lun}.bin (from sector 2 onward)
                    let backup_start = (ss as usize * 2).min(data.len());
                    std::fs::write(format!("{storedir}/gpt_backup{lun}.bin"), &data[backup_start..])?;
                    if args.genxml {
                        g.generate_rawprogram(*lun, ss as usize, &storedir)?;
                    }
                    // python skip uses fnmatch patterns; simple glob-ish match
                    let skipped: Vec<&String> = skip
                        .iter()
                        .filter(|pat| {
                            g.partentries.keys().any(|name| {
                                glob_match(pat, name) || name == *pat
                            })
                        })
                        .collect();
                    for (name, p) in &g.partentries {
                        if skipped.iter().any(|s| *s == name) {
                            continue;
                        }
                        let out = format!("{storedir}/{name}.bin");
                        println!("Dumping partition {name} with sector count {} as {out}.", p.sectors);
                        let _ = fh.cmd_read(*lun, p.sector, p.sectors, &out, true);
                    }
                } else {
                    eprintln!("Couldn't fetch GPT on lun {lun}");
                }
            }
            return Ok(());
        }
    
        if let Some(filename) = &args.rf {
            for lun in luns {
                if let Some((_, g)) = fh.get_gpt(*lun, Some(ss))? {
                    let out = if luns.len() > 1 { format!("{filename}.lun{lun}") } else { filename.clone() };
                    println!("Dumping flash with sector count {} as {out}.", g.totalsectors);
                    fh.cmd_read(*lun, 0, g.totalsectors, &out, true)?;
                }
            }
            return Ok(());
        }
    
        if let Some(parts) = &args.rs {
            let (start, nsect, filename) = (parts[0].clone(), parts[1].clone(), parts[2].clone());
            let start: u64 = parse_num(&start)?;
            let nsect: u64 = parse_num(&nsect)?;
            for lun in luns {
                let out = if luns.len() > 1 { format!("{filename}.lun{lun}") } else { filename.clone() };
                fh.cmd_read(*lun, start, nsect, &out, true)?;
            }
            return Ok(());
        }
    
        if let Some(parts) = &args.w {
            if args.skipwrite {
                eprintln!("[edl] --skipwrite set: refusing to write.");
                return Ok(());
            }
            let (partitionname, filename) = (parts[0].clone(), parts[1].clone());
            let parts_list: Vec<&str> = partitionname.split(',').collect();
            let files: Vec<&str> = filename.split(',').collect();
            if parts_list.len() != files.len() {
                return Err(anyhow!("You need to give as many filenames as given partitions."));
            }
            for (i, partition) in parts_list.iter().enumerate() {
                let size = std::fs::metadata(files[i])?.len();
                let sectors = size.div_ceil(ss as u64);
                let (lun, start) = if partition.eq_ignore_ascii_case("gpt") {
                    (args.lun.unwrap_or(0), 0)
                } else {
                    let mut found = None;
                    for l in luns {
                        if let Some((_, g)) = fh.get_gpt(*l, Some(ss))? {
                            if let Some(p) = g.partentries.get(partition.to_lowercase().as_str())
                                .or_else(|| g.partentries.get(partition as &str))
                            {
                                if sectors > p.sectors {
                                    return Err(anyhow!(
                                        "Error: {} has {sectors} sectors but partition only has {}.",
                                        files[i], p.sectors
                                    ));
                                }
                                found = Some((*l, p.sector));
                                break;
                            }
                        }
                    }
                    found.ok_or_else(|| anyhow!("Couldn't detect partition: {partition}"))?
                };
                if fh.cmd_program(lun, start, files[i], true)? {
                    println!("Wrote {} to sector {start}.", files[i]);
                } else {
                    eprintln!("Error writing {} to sector {start}.", files[i]);
                }
            }
            return Ok(());
        }
    
        if let Some(dir) = &args.wl {
            if args.skipwrite {
                eprintln!("[edl] --skipwrite set: refusing to write.");
                return Ok(());
            }
            let lun = args.lun.unwrap_or(0);
            let (_, g) = fh
                .get_gpt(lun, Some(ss))?
                .ok_or_else(|| anyhow!("Can not fetch GPT table from device"))?;
            for entry in std::fs::read_dir(dir)?.flatten() {
                let path = entry.path();
                let name = path.file_name().unwrap().to_string_lossy().to_string();
                let stem = name
                    .strip_suffix(".bin")
                    .or_else(|| name.strip_suffix(".img"))
                    .or_else(|| name.strip_suffix(".mbn"))
                    .unwrap_or(&name);
                if let Some(p) = g.partentries.get(stem) {
                    println!("Writing {} to partition {}.", path.display(), p.name);
                    let _ = fh.cmd_program(lun, p.sector, path.to_str().unwrap(), true);
                } else {
                    println!("Can't find a partition named {stem} in the gpt, but continuing anyway.");
                }
            }
            return Ok(());
        }
    
        if let Some(filename) = &args.wf {
            if args.skipwrite {
                eprintln!("[edl] --skipwrite set: refusing to write.");
                return Ok(());
            }
            let lun = args.lun.unwrap_or(0);
            let size = std::fs::metadata(filename)?.len();
            let sectors = size.div_ceil(ss as u64);
            fh.cmd_program(lun, 0, filename, true)?;
            let _ = sectors;
            return Ok(());
        }
    
        if let Some(parts) = &args.ws {
            if args.skipwrite {
                eprintln!("[edl] --skipwrite set: refusing to write.");
                return Ok(());
            }
            let (start, filename) = (parts[0].clone(), parts[1].clone());
            let start: u64 = parse_num(&start)?;
            let lun = args.lun.unwrap_or(0);
            fh.cmd_program(lun, start, &filename, true)?;
            return Ok(());
        }
    
        if let Some(parts) = &args.qfil {
            if args.skipwrite {
                eprintln!("[edl] --skipwrite set: refusing to write.");
                return Ok(());
            }
            let (rawprogram, patch, imagedir) = (parts[0].clone(), parts[1].clone(), parts[2].clone());
            let ok = qfil::run(fh, &rawprogram, &patch, &imagedir, ss)?;
            if !ok {
                return Err(anyhow!("qfil: one or more operations failed"));
            }
            return Ok(());
        }

        if let Some(partition) = &args.e {
            if args.skipwrite {
                eprintln!("[edl] --skipwrite set: refusing to write.");
                return Ok(());
            }
            let lun = args.lun.unwrap_or(0);
            let (_, g) = fh
                .get_gpt(lun, Some(ss))?
                .ok_or_else(|| anyhow!("Couldn't fetch GPT"))?;
            let p = g
                .partentries
                .get(&partition.to_lowercase())
                .or_else(|| g.partentries.get(partition as &str))
                .ok_or_else(|| anyhow!("Couldn't detect partition: {partition}"))?;
            fh.cmd_erase(lun, p.sector, p.sectors, true)?;
            return Ok(());
        }
    
        if let Some(parts) = &args.es {
            if args.skipwrite {
                eprintln!("[edl] --skipwrite set: refusing to write.");
                return Ok(());
            }
            let start: u64 = parse_num(&parts[0])?;
            let nsect: u64 = parse_num(&parts[1])?;
            let lun = args.lun.unwrap_or(0);
            fh.cmd_erase(lun, start, nsect, true)?;
            return Ok(());
        }
    
        if let Some(filename) = &args.footer {
            // python parity (firehose_client.py:477-508): scan known footer
            // partitions, read the LAST (0x4000/sector_size) sectors of that
            // partition, accept when the first dword & 0xFFFFFFF0 == 0xD0B5B1C0.
            let footer_sectors = (0x4000u64 / ss as u64).max(1);
            let pnames = ["userdata2", "metadata", "userdata", "reserved1", "reserved2", "reserved3"];
            for lun in luns {
                let Some((_, g)) = fh.get_gpt(*lun, Some(ss))? else { break };
                let mut matched = false;
                for pname in pnames {
                    let Some(p) = g.partentries.get(pname) else { continue };
                    matched = true;
                    println!("[edl] Detected partition: {pname}");
                    let start = p.sector + (p.sectors.saturating_sub(footer_sectors));
                    let rsp = fh.cmd_read_buffer(*lun as u32, start, footer_sectors, true)?;
                    if rsp.data.len() < 4 {
                        continue;
                    }
                    let val = u32::from_le_bytes([rsp.data[0], rsp.data[1], rsp.data[2], rsp.data[3]]);
                    if (val & 0xFFFFFFF0) == 0xD0B5B1C0 {
                        std::fs::write(filename, &rsp.data)?;
                        println!("[edl] Dumped footer from {pname} as {filename}.");
                        return Ok(());
                    }
                }
                if !matched {
                    println!("[edl] No footer partition found on lun {lun}");
                }
            }
            eprintln!("[edl] Error: Couldn't detect footer partition.");
            std::process::exit(1);
        }
    
        if let Some(parts) = &args.ep {
            if args.skipwrite {
                eprintln!("[edl] --skipwrite set: refusing to write.");
                return Ok(());
            }
            // python parity (firehose_client.py:860-884): erase <sectors> from
            // <partitionname>'s start sector.
            let (partitionname, sectors_s) = (parts[0].clone(), parts[1].clone());
            let sectors: u64 = parse_num(&sectors_s)?;
            let lun = args.lun.unwrap_or(0);
            let (_, g) = fh
                .get_gpt(lun, Some(ss))?
                .ok_or_else(|| anyhow!("Couldn't fetch GPT"))?;
            let p = g
                .partentries
                .get(&partitionname.to_lowercase())
                .or_else(|| g.partentries.get(partitionname.as_str()))
                .ok_or_else(|| anyhow!("Couldn't detect partition: {partitionname}"))?;
            fh.cmd_erase(lun, p.sector, sectors, true)?;
            println!(
                "Erased {partitionname} starting at sector {} with sector count {sectors}.",
                p.sector
            );
            return Ok(());
        }

        // --- peek / poke family (loader memory commands) ---
        let check_peek = || -> Result<()> {
            if !fh.supported_functions.is_empty()
                && !fh.supported_functions.iter().any(|f| f.eq_ignore_ascii_case("peek"))
            {
                anyhow::bail!("Peek command isn't supported by edl loader");
            }
            Ok(())
        };

        if let Some(parts) = &args.peek {
            check_peek()?;
            let offset = parse_num(&parts[0])?;
            let length: u32 = parse_num(&parts[1])? as u32;
            let filename = &parts[2];
            fh.cmd_peek(offset, length, filename, true)?;
            println!("Dumped {length} bytes from offset {offset:#x} as {filename}.");
            return Ok(());
        }
        if let Some(parts) = &args.peekhex {
            check_peek()?;
            let offset = parse_num(&parts[0])?;
            let length: u32 = parse_num(&parts[1])? as u32;
            let data = fh.cmd_peek(offset, length, "", true)?;
            println!("{}", data.iter().map(|b| format!("{b:02x}")).collect::<String>());
            return Ok(());
        }
        if let Some(offset_s) = &args.peekdword {
            check_peek()?;
            let offset = parse_num(offset_s)?;
            let data = fh.cmd_peek(offset, 4, "", true)?;
            if data.len() == 4 {
                println!("{:#x}", u32::from_le_bytes([data[0], data[1], data[2], data[3]]));
            }
            return Ok(());
        }
        if let Some(offset_s) = &args.peekqword {
            check_peek()?;
            let offset = parse_num(offset_s)?;
            let data = fh.cmd_peek(offset, 8, "", true)?;
            if data.len() == 8 {
                println!("{:#x}", u64::from_le_bytes(data[..8].try_into().unwrap()));
            }
            return Ok(());
        }
        if let Some(filename) = &args.memtbl {
            // python reads the memtbl via a known chipset offset; the chipset
            // table isn't ported, so read from the common 0x200000 memtbl ptr.
            check_peek()?;
            let data = fh.cmd_peek(0x200000, 0x1000, filename, true)?;
            println!("Dumped memtbl ({} bytes) as {filename}.", data.len());
            return Ok(());
        }
        if let Some(parts) = &args.poke {
            check_peek()?;
            let offset = parse_num(&parts[0])?;
            fh.cmd_poke(offset, &[], &parts[1], true)?;
            return Ok(());
        }
        if let Some(parts) = &args.pokehex {
            check_peek()?;
            let offset = parse_num(&parts[0])?;
            let hexstr: String = parts[1].chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            let data = crate::firehose::decode_hex_pub(&hexstr)?;
            fh.cmd_poke(offset, &data, "", true)?;
            return Ok(());
        }
        if let Some(parts) = &args.pokedword {
            check_peek()?;
            let offset = parse_num(&parts[0])?;
            let v = parse_num(&parts[1])? as u32;
            fh.cmd_poke(offset, &v.to_le_bytes(), "", true)?;
            return Ok(());
        }
        if let Some(parts) = &args.pokeqword {
            check_peek()?;
            let offset = parse_num(&parts[0])?;
            let v = parse_num(&parts[1])?;
            fh.cmd_poke(offset, &v.to_le_bytes(), "", true)?;
            return Ok(());
        }
        if let Some(parts) = &args.memcpy {
            check_peek()?;
            // python (edl.py memcpy <srcoffset> <size> <dstoffset>): peek src,
            // poke dst.
            let src = parse_num(&parts[0])?;
            let size: u32 = parse_num(&parts[1])? as u32;
            let dst = parse_num(&parts[2])?;
            let data = fh.cmd_peek(src, size, "", true)?;
            if !data.is_empty() && fh.cmd_poke(dst, &data, "", true)? {
                println!("Copied {size} bytes from {src:#x} to {dst:#x}.");
                return Ok(());
            }
            return Err(anyhow!("memcpy failed"));
        }

        // --- raw firehose command passthrough ---
        if let Some(cmd) = &args.send {
            let resp = fh.cmd_send(cmd)?;
            println!("\n{resp}");
            return Ok(());
        }
        if let Some(file) = &args.xml {
            fh.cmd_xml(file)?;
            return Ok(());
        }
        if let Some(s) = &args.rawxml {
            fh.cmd_rawxml(s)?;
            return Ok(());
        }

        if let Some(lun_num) = args.setbootablestoragedrive {
            if fh.cmd_setbootablestoragedrive(lun_num) {
                return Ok(());
            }
            return Err(anyhow!("setbootablestoragedrive failed"));
        }

        if args.getactiveslot {
            // python parity (firehose_client.py:646-670): check boot_a/boot_b
            // active flag in the backup GPT.
            let lun = args.lun.unwrap_or(0);
            let (_, g) = fh
                .get_gpt(lun, Some(ss))?
                .ok_or_else(|| anyhow!("Couldn't fetch GPT"))?;
            for (slot, partname) in [("a", "boot_a"), ("b", "boot_b")] {
                if let Some(p) = g.partentries.get(partname) {
                    let active = ((p.flags >> (crate::gpt::AB_FLAG_OFFSET * 8)) & 0xFF)
                        & crate::gpt::AB_PARTITION_ATTR_SLOT_ACTIVE
                        == crate::gpt::AB_PARTITION_ATTR_SLOT_ACTIVE;
                    if active {
                        println!("Current active slot: {slot}");
                        return Ok(());
                    }
                }
            }
            return Err(anyhow!("Can't detect active slot. Please make sure your device has slot A/B"));
        }

        if let Some(slot) = &args.setactiveslot {
            // A full setactiveslot port patches GPT entries + CRCs and fires
            // <patch> commands (python firehose.py:1350-1500, ~150 lines).
            // Error honestly until ported.
            let _ = slot;
            return Err(anyhow!(
                "setactiveslot is not implemented in this Rust port yet (GPT patch/CRC rewrite path pending)."
            ));
        }

        if args.memorydump {
            return Err(anyhow!("memorydump requires a 0x900E streaming-mode device; streaming mode is not implemented in this Rust port."));
        }
        if args.server {
            return Err(anyhow!("server (tcp/ip) is not implemented in this Rust port."));
        }
        if let Some(parts) = &args.modules {
            let _ = parts;
            return Err(anyhow!("modules (submodules like oemunlock) are not implemented in this Rust port."));
        }
        if let Some(f) = &args.provision {
            let _ = f;
            return Err(anyhow!("provision (UFS) is not implemented in this Rust port."));
        }

        if args.secureboot || args.pbl.is_some() || args.qfp.is_some() {
            return Err(anyhow!("secureboot/pbl/qfp need peek support in the loader; not implemented in this Rust port yet."));
        }
    
        
    Ok(())
}


fn run(args: Args) -> Result<()> {
    let mut t = open_transport(&args)?;
    let (vid, pid) = resolve_vid_pid(&args);
    t.connect(vid, pid)?;

    // --- Sahara stage ---
    // Detect mode; if the device sat silent and was bus-reset (leftover state
    // after a previous run), the node died — re-discover and reconnect like
    // python's "Waiting for the device" loop.
    // Detect mode; if the device sat silent and was bus-reset (leftover state
    // after a previous run), the node died — re-discover and reconnect like
    // python's "Waiting for the device" loop. Recursion keeps borrows clean.
    // Detect mode. If the device sat silent and was bus-reset (leftover state
    // after a previous run), the node died — re-discover and reconnect like
    // python's "Waiting for the device" loop. Sahara state (mode/info/
    // programmer) is plain data, so we clone it out and rebuild the object
    // after the (possibly reconnected) transport is final.
    let mut mode = String::new();
    let mut det_info = sahara::SaharaInfo { version: 2, ..Default::default() };
    let mut det_prog: Option<String> = None;
    for attempt in 0..3 {
        let mut s = sahara::Sahara::new(t.as_mut(), args.debugmode);
        mode = s.connect();
        if mode != "reset" {
            det_info = s.info.clone();
            det_prog = s.programmer.clone();
            break;
        }
        // s dropped at end of iteration (borrow released).
        if attempt == 2 {
            return Err(anyhow!("Device still silent after 3 resets — replug the cable."));
        }
        std::thread::sleep(std::time::Duration::from_millis(1200));
        t = open_transport(&args)?;
        t.connect(vid, pid)?;
    }
    let mut sah = sahara::Sahara::new(t.as_mut(), args.debugmode);
    sah.info = det_info;
    sah.programmer = det_prog;


    let loaderdb = loader_db::LoaderDb::scan("Loaders");

    let mut programmer = args.loader.clone();
    if mode == "sahara" {
        let version = sah.info.version.max(2);
        if sah.cmd_info(version, &loaderdb) {
            if programmer.is_none() {
                programmer = sah.programmer.clone();
            }
        }
        if let Some(prog) = &programmer {
            mode = sah.upload_loader(version, prog)?;
        } else if mode == "sahara" && args.memory.is_none() {
            // No loader: only memory-debug / nop / reset paths make sense.
            if args.reset.is_some() || args.nop {
                return Err(anyhow!("No suitable loader found; --reset/--nop require a firehose loader (--loader path)"));
            }
            return Err(anyhow!(
                "Error, couldn't find suitable enprg/nprg loader :( — place loaders in ./Loaders or pass --loader"
            ));
        }
    }

    if mode == "nandprg" || mode == "enandprg" {
        return Err(anyhow!(
            "Streaming ({mode}) mode detected: streaming read/write is only partially implemented in this Rust port; use firehose loaders."
        ));
    }

    if mode != "firehose" {
        return Err(anyhow!("Failed to reach firehose mode (mode={mode})"));
    }

    println!("[edl] Successfully uploaded programmer :)");
    std::thread::sleep(std::time::Duration::from_millis(300));

    // --- Firehose stage ---
    let mut fh = firehose::Firehose::new(t.as_mut());
    fh.connect(); // drain loader boot log (python firehose.connect())
    fh.skipresponse = args.skipresponse;
    fh.debug = args.debugmode;
    if let Some(m) = &args.memory {
        fh.cfg.memory_name = m.clone();
    } else {
        fh.cfg.memory_name = "eMMC".into();
    }
    if let Some(s) = args.sectorsize {
        fh.cfg.sector_size = s;
    }
    fh.cfg.skip_storage_init = args.skipstorageinit;
    fh.cfg.skip_write = args.skipwrite;
    fh.cfg.max_payload_size_to_target = args.maxpayload;
    fh.configure()?;

    let luns = fh.getluns(args.lun);
        let ss = fh.cfg.sector_size;
    let luns_ref = &luns;
    let dispatch_result = dispatch(&mut fh, &args, luns_ref, ss);

        dispatch_result
}

/// Minimal fnmatch-style glob (python fnmatch.filter): '*' and '?'.
fn glob_match(pat: &str, name: &str) -> bool {
    fn rec(p: &[u8], n: &[u8]) -> bool {
        if p.is_empty() {
            return n.is_empty();
        }
        match p[0] {
            b'*' => {
                for i in 0..=n.len() {
                    if rec(&p[1..], &n[i..]) {
                        return true;
                    }
                }
                false
            }
            b'?' => !n.is_empty() && rec(&p[1..], &n[1..]),
            c => !n.is_empty() && n[0].eq_ignore_ascii_case(&c) && rec(&p[1..], &n[1..]),
        }
    }
    rec(pat.as_bytes(), name.as_bytes())
}

fn parse_num(s: &str) -> Result<u64> {
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).map_err(Into::into)
    } else {
        s.parse().map_err(Into::into)
    }
}
