//! Unit tests for the qfil module: XML parsing, NUM_DISK_SECTORS expression
//! evaluation, and a full run() against a fake host. GPLv3.

use std::cell::RefCell;
use termux_edl_rs::qfil::{eval_start_sector, parse_elements, run, QfilHost};

#[test]
fn test_parse_program_elements() {
    let xml = r#"<?xml version="1.0" ?>
<data>
  <program SECTOR_SIZE_IN_BYTES="512" filename="boot.img" label="boot" start_sector="217122" physical_partition_number="0" />
  <program file_partition="false" />
  <programs should_not_match="1" />
</data>"#;
    let elems = parse_elements(xml, "program");
    assert_eq!(elems.len(), 2);
    assert_eq!(elems[0].get("filename"), Some("boot.img"));
    assert_eq!(elems[0].get("start_sector"), Some("217122"));
    assert_eq!(elems[0].get("physical_partition_number"), Some("0"));
    assert_eq!(elems[1].get("file_partition"), Some("false"));
    // attribute order preserved (patch re-serialisation parity)
    assert_eq!(elems[0].attrs[0].0, "SECTOR_SIZE_IN_BYTES");
}

#[test]
fn test_parse_patch_elements_multiline() {
    let xml = r#"<?xml version="1.0" ?>
<patches>
 <patch SECTOR_SIZE_IN_BYTES="512" filename="DISK"
        start_sector="73728" size_in_bytes="4096" />
</patches>"#;
    let elems = parse_elements(xml, "patch");
    assert_eq!(elems.len(), 1);
    assert_eq!(elems[0].get("filename"), Some("DISK"));
}

#[test]
fn test_eval_start_sector() {
    assert_eq!(eval_start_sector("217122", 737280).unwrap(), 217122);
    assert_eq!(eval_start_sector("NUM_DISK_SECTORS", 737280).unwrap(), 737280);
    assert_eq!(
        eval_start_sector("NUM_DISK_SECTORS-34.", 737280).unwrap(),
        737246
    );
    assert_eq!(
        eval_start_sector("NUM_DISK_SECTORS-34.*2", 737280).unwrap(),
        737212
    );
    assert_eq!(
        eval_start_sector("NUM_DISK_SECTORS-34.*2+8", 737280).unwrap(),
        737220
    );
    assert_eq!(
        eval_start_sector("NUM_DISK_SECTORS/2", 737280).unwrap(),
        368640
    );
    assert!(eval_start_sector("garbage", 1).is_err());
}

struct FakeHost {
    programs: RefCell<Vec<(u32, u64, String)>>,
    patches: RefCell<Vec<String>>,
    bootable: RefCell<Option<u32>>,
}

impl QfilHost for FakeHost {
    fn gpt_total_sectors(&mut self, _lun: u32, _ss: u32) -> anyhow::Result<u64> {
        Ok(737280)
    }
    fn program_file(&mut self, lun: u32, start: u64, filename: &str) -> anyhow::Result<bool> {
        self.programs.borrow_mut().push((lun, start, filename.to_string()));
        Ok(true)
    }
    fn send_patch(&mut self, cmd: &str) -> anyhow::Result<bool> {
        self.patches.borrow_mut().push(cmd.to_string());
        Ok(true)
    }
    fn set_bootable(&mut self, partition: u32) -> bool {
        *self.bootable.borrow_mut() = Some(partition);
        true
    }
}

#[test]
fn test_qfil_run_end_to_end() {
    let dir = std::env::temp_dir().join(format!("qfiltest_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("boot.img"), vec![0xABu8; 600]).unwrap();
    std::fs::write(
        dir.join("rawprogram0.xml"),
        r#"<?xml version="1.0" ?>
<data>
  <program SECTOR_SIZE_IN_BYTES="512" filename="boot.img" label="sbl1" start_sector="217122" physical_partition_number="0" />
  <program SECTOR_SIZE_IN_BYTES="512" filename="tail.img" label="tail" start_sector="NUM_DISK_SECTORS-34." physical_partition_number="0" />
</data>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("patch0.xml"),
        r#"<?xml version="1.0" ?>
<patches>
 <patch SECTOR_SIZE_IN_BYTES="512" filename="DISK" start_sector="1" size_in_bytes="512" />
 <patch SECTOR_SIZE_IN_BYTES="512" filename="OTHER" start_sector="9" size_in_bytes="16" />
</patches>"#,
    )
    .unwrap();
    std::fs::write(dir.join("tail.img"), vec![0x11u8; 100]).unwrap();

    let mut host = FakeHost {
        programs: RefCell::new(Vec::new()),
        patches: RefCell::new(Vec::new()),
        bootable: RefCell::new(None),
    };
    let ok = run(&mut host, "rawprogram0.xml", "patch0.xml", dir.to_str().unwrap(), 512).unwrap();
    assert!(ok);

    let programs = host.programs.borrow();
    assert_eq!(programs.len(), 2);
    assert_eq!(programs[0], (0, 217122, dir.join("boot.img").to_string_lossy().to_string()));
    assert_eq!(programs[1].1, 737246); // NUM_DISK_SECTORS-34.
    assert_eq!(programs[1].2, dir.join("tail.img").to_string_lossy().to_string());

    let patches = host.patches.borrow();
    assert_eq!(patches.len(), 1); // only filename="DISK"
    assert!(patches[0].contains(" <patch SECTOR_SIZE_IN_BYTES=\"512\" filename=\"DISK\""));
    assert!(patches[0].contains("start_sector=\"1\" size_in_bytes=\"512\" />\n  </data>"));

    // find_bootable_partition: sbl1 found -> bootable=0
    assert_eq!(*host.bootable.borrow(), Some(0));

    // missing image file -> success=false
    std::fs::remove_file(dir.join("tail.img")).unwrap();
    let mut host2 = FakeHost {
        programs: RefCell::new(Vec::new()),
        patches: RefCell::new(Vec::new()),
        bootable: RefCell::new(None),
    };
    let ok2 = run(&mut host2, "rawprogram0.xml", "patch0.xml", dir.to_str().unwrap(), 512).unwrap();
    assert!(!ok2);
    let _ = std::fs::remove_dir_all(&dir);
}
