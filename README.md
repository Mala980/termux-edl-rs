# termux-edl-rs

Rust rewrite of the **termux-edl** branch of [bkerler/edl](https://github.com/bkerler/edl)
([Haris131/termux-edl @ `termux-edl`](https://github.com/Haris131/termux-edl)) — a Qualcomm
Sahara / Firehose EDL client designed to run on **Android/Termux** and **Linux
arm64 / armv7**. GPLv3, same as the original (port of B.Kerler's GPLv3 code).

Commands work **exactly like the Python client**: both `edl-rs printgpt` (positional,
python-style) and `edl-rs --printgpt` (flag-style) are accepted.

## What works

- USB transport via libusb (rusb); on Termux the device node is opened through
  `termux-usb -E -r <node>` + `libusb_wrap_sys_device` — **no need to install libusb
  in Termux** (it is built into the CI binary).
- Sahara handshake & chip info (v1/v2 + V3 extended chip info, pkhash read before
  loader lookup, 32/64-bit loader upload).
- Firehose: configure (payload-size retry), read / read-buffer, program (**QCSparse
  images are auto-unpacked**), erase (falls back to program-zeros when the loader
  refuses native `<erase>`), peek/poke (incl. hex/dword/qword + memcpy), memtbl,
  send/xml/rawxml, setbootablestoragedrive, getstorageinfo, nop, reset.
- GPT: parsing/printing identical to python (`printgpt`, `gpt <dir>`),
  `generate_rawprogram` (`--genxml` with `rl`/`gpt`), partition read/write
  (`r`, `rl` with `--skip=`, `rf`, `rs`, `w`, `wl`, `wf`, `ws`), erase (`e`, `es`, `ep`),
  crypto footer scan (`footer <file>`: pnames + magic `0xD0B5B1C0`).
- QFIL raw programming: `qfil rawprogram0.xml patch0.xml imagedir` — rawprogram/patch
  XML parsing, `NUM_DISK_SECTORS` arithmetic evaluation (negative values refused),
  bootable partition detection (`setbootablestoragedrive`).
- Loader database (`Loaders/` directory, `<hwid>_<pkhash>_*.bin` naming, msmid soc
  conversion).
- Unit + e2e tests (22 green): HDLC CRC/escape, XML, GPT, loader-db, QFIL parser
  (incl. byte-parity patch serialization), QCSparse (cross-verified byte-identical
  against the python `QCSparse`).

## Honest stubs (explicit error, not silent)

`setactiveslot`, `secureboot`, `pbl`, `qfp`, `memorydump`, `server`, `modules`,
`provision` are not ported yet; calling them prints a clear error.

## Known deviations from python (documented, wire-identical for eMMC/UFS flows)

- `wl` continues on unmatched files instead of python's fail-fast.
- Raw XML differs in whitespace (loaders parse XML — no effect).
- NAND/spinor branches of `rf`/`get_gpt` are not ported (eMMC/UFS unaffected).
- `memcpy` takes `<src> <size> <dst>` and copies host-side (python uses the
  device-side firehose memcpy with 2 args).
- `memtbl` uses a fixed offset `0x200000` (python has a per-chipset table).

## Build (via GitHub CI — recommended on-device)

Binaries for `aarch64-linux-android` (Termux), `armv7-linux-androideabi` (Termux 32-bit),
`aarch64/armv7/x86_64-unknown-linux-musl` are built by GitHub Actions on every push and
attached to the rolling **ci-builds** release (`v*` tags also supported).

```bash
# Termux: download the latest aarch64 binary
gh release download ci-builds --repo Mala980/termux-edl-rs \
  -p 'edl-rs-aarch64-linux-android.tar.gz'
tar xzf edl-rs-aarch64-linux-android.tar.gz
```

## Build locally

```bash
cargo build --release
# cross-compile for Termux:
rustup target add aarch64-linux-android
# needs the Android NDK linker configured in .cargo/config.toml
```

## Usage (Termux — python-style commands)

```bash
termux-setup-storage
termux-usb -l                       # find your device node
termux-usb -r /dev/bus/usb/001/016  # grant raw access (run as needed)

# optional wire log of every USB exchange
EDL_LOGFILE=/sdcard/edl_wire.log ./edl-rs-aarch64-linux-android printgpt

# list EDL devices
edl-rs --list

# print partition table (auto-detects 05c6:9008)
edl-rs printgpt

# with a specific loader (recommended)
edl-rs --loader Loaders/007050e100000000_4614048173062ae4_fhprg_peek.bin printgpt

# read / write partitions
edl-rs r boot boot.bin
edl-rs w boot boot.img           # raw or QCSparse images both supported

# dump all partitions (skip some, write rawprogram XML)
edl-rs rl dumps --skip=userdata,cache --genxml

# erase a partition
edl-rs e boot

# read/write at raw sector offset
edl-rs rs 0 4 sector0.bin
edl-rs ws 0 4 sector0.bin

# crypto footer
edl-rs footer foot.bin

# QFIL raw programming
edl-rs qfil rawprogram0.xml patch0.xml imagedir

# peek / poke memory
edl-rs peek 0x00000000 0x100 dump.bin
edl-rs peekdword 0x00000000
edl-rs poke 0x00000000 0x8 poke.bin

# send raw firehose xml
edl-rs send 0x10
edl-rs xml cmd.xml
edl-rs rawxml '<?xml version="1.0" ?><data><nop /></data>'

# storage info & slot
edl-rs getstorageinfo
edl-rs getactiveslot

# reset (reset|off|edl)
edl-rs reset
edl-rs reset --resetmode=edl

# UFS multi-LUN
edl-rs --memory=ufs --lun=1 printgpt
```

On regular Linux, EDL devices need udev permission:

```bash
sudo sh -c "echo 'SUBSYSTEM==\"usb\", ATTRS{idVendor}==\"05c6\", ATTRS{idProduct}==\"9008\", MODE=\"0666\"' >> /etc/udev/rules.d/99-edl.rules"
```

## Credits

- (c) B.Kerler 2018–2025 — original `edl` (GPLv3).
- Haris131 — termux-edl branch (Termux USB transport ideas).
- Rust port: Mala980.
