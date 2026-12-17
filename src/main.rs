//! CLI kompak: kompres/dekompres (streaming, mendukung stdin/stdout), info, dan benchmark.

use kompak::{compress_stream, decompress_stream, Codec, Config, Limits, Mode, Stats};
use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

const USAGE: &str = "\
kompak - kompresi lossless (RLE / LZ / Huffman / LZH + mode adaptif)

Pemakaian:
  kompak c <input|-> [-o out|-] [opsi]    kompres (default: <input>.kpk; '-' = stdin/stdout)
  kompak d <input|-> [-o out|-] [opsi]    dekompres
  kompak info <file.kpk>                  verifikasi stream dan tampilkan statistik per codec
  kompak bench [file...] [opsi]           benchmark semua codec (tanpa file: data sintetis)

Opsi:
  --codec auto|rle|lz|huffman|lzh|store   pilihan codec (default auto = adaptif per blok)
  -l, --level 1..9                        1 tercepat .. 9 rasio terbaik (default 6)
  --block-size UKURAN                     ukuran blok, mis. 64k, 256k, 1m (default 256k)
  --max-memory UKURAN                     batas memori kerja (default 256m)
  --max-output UKURAN                     batas ukuran output (default tanpa batas)
  --no-checksum                           tanpa CRC-32 per blok
  --runs N                                (bench) jumlah ulangan, ambil terbaik (default 3)
  --size UKURAN                           (bench, sintetis) ukuran tiap dataset (default 4m)

UKURAN menerima sufiks k/m/g (basis 1024).
";

struct Cli {
    pos: Vec<String>,
    out: Option<String>,
    mode: Mode,
    level: u8,
    block: Option<usize>,
    max_mem: Option<usize>,
    max_out: Option<u64>,
    checksum: bool,
    runs: usize,
    size: usize,
}

fn parse_size(s: &str) -> Result<u64, String> {
    let s = s.trim().to_ascii_lowercase();
    let (num, mul) = match s.chars().last() {
        Some('k') => (&s[..s.len() - 1], 1u64 << 10),
        Some('m') => (&s[..s.len() - 1], 1 << 20),
        Some('g') => (&s[..s.len() - 1], 1 << 30),
        _ => (&s[..], 1),
    };
    num.parse::<u64>().map(|n| n.saturating_mul(mul)).map_err(|_| format!("ukuran tidak valid: {s}"))
}

fn parse() -> Result<(String, Cli), String> {
    let mut it = std::env::args().skip(1);
    let cmd = it.next().ok_or(USAGE)?;
    let mut c = Cli {
        pos: vec![],
        out: None,
        mode: Mode::Auto,
        level: 6,
        block: None,
        max_mem: None,
        max_out: None,
        checksum: true,
        runs: 3,
        size: 4 << 20,
    };
    while let Some(a) = it.next() {
        let mut val = |n: &str| it.next().ok_or(format!("{n} butuh nilai"));
        match a.as_str() {
            "-o" | "--out" => c.out = Some(val("-o")?),
            "--codec" => {
                let v = val("--codec")?;
                c.mode = if v == "auto" {
                    Mode::Auto
                } else {
                    Mode::Fixed(Codec::from_name(&v).ok_or(format!("codec tidak dikenal: {v}"))?)
                };
            }
            "-l" | "--level" => c.level = val("--level")?.parse().map_err(|_| "level harus angka 1..9")?,
            "--block-size" => c.block = Some(parse_size(&val("--block-size")?)? as usize),
            "--max-memory" => c.max_mem = Some(parse_size(&val("--max-memory")?)? as usize),
            "--max-output" => c.max_out = Some(parse_size(&val("--max-output")?)?),
            "--no-checksum" => c.checksum = false,
            "--runs" => c.runs = val("--runs")?.parse::<usize>().map_err(|_| "runs harus angka")?.max(1),
            "--size" => c.size = parse_size(&val("--size")?)? as usize,
            "-h" | "--help" => return Err(USAGE.into()),
            "-" => c.pos.push(a),
            s if s.starts_with('-') => return Err(format!("opsi tidak dikenal: {s}\n\n{USAGE}")),
            _ => c.pos.push(a),
        }
    }
    Ok((cmd, c))
}

impl Cli {
    fn config(&self) -> Config {
        let mut cfg = Config { mode: self.mode, level: self.level, checksum: self.checksum, ..Config::default() };
        if let Some(b) = self.block {
            cfg.block_size = b;
        }
        if let Some(m) = self.max_mem {
            cfg.limits.max_memory = m;
        }
        if let Some(o) = self.max_out {
            cfg.limits.max_output = o;
        }
        cfg
    }
    fn limits(&self) -> Limits {
        self.config().limits
    }
}

fn open_in(path: &str) -> Result<Box<dyn Read>, String> {
    if path == "-" {
        Ok(Box::new(io::stdin().lock()))
    } else {
        Ok(Box::new(File::open(path).map_err(|e| format!("{path}: {e}"))?))
    }
}

struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

// The link creates a new name atomically, even if a competing writer won
// after the initial check. Never fall back to a clobbering rename.
fn publish(
    out: Option<&PathBuf>,
    run: impl FnOnce(&mut dyn Write) -> kompak::Result<Stats>,
) -> kompak::Result<Stats> {
    let Some(dest) = out else {
        let mut stdout = BufWriter::new(io::stdout().lock());
        let stats = run(&mut stdout)?;
        stdout.flush()?;
        return Ok(stats);
    };
    if dest.try_exists()? {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "file tujuan sudah ada").into());
    }
    let path = dest.with_file_name(format!(".kompak-{}.tmp", std::process::id()));
    if path == *dest {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "nama tujuan dicadangkan").into());
    }
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(&path)?;
    let temp = Temporary(path);
    let mut writer = BufWriter::new(file);
    let stats = run(&mut writer)?;
    writer.flush()?;
    writer.get_ref().sync_all()?;
    drop(writer);
    std::fs::hard_link(&temp.0, dest)?;
    Ok(stats)
}

fn decode_file(mut r: impl Read, w: impl Write, limits: &Limits) -> kompak::Result<Stats> {
    let stats = decompress_stream(&mut r, w, limits)?;
    if io::copy(&mut r.take(1), &mut io::sink())? != 0 {
        return Err(kompak::Error::Corrupt("data tambahan setelah penutup"));
    }
    Ok(stats)
}

fn out_path(cli: &Cli, input: &str, compressing: bool) -> Option<PathBuf> {
    match cli.out.as_deref() {
        Some("-") => None,
        Some(p) => Some(PathBuf::from(p)),
        None if input == "-" => None,
        None if compressing => Some(PathBuf::from(format!("{input}.kpk"))),
        None => Some(match input.strip_suffix(".kpk") {
            Some(s) => PathBuf::from(s),
            None => PathBuf::from(format!("{input}.out")),
        }),
    }
}

fn mbs(bytes: usize, secs: f64) -> f64 {
    bytes as f64 / 1_048_576.0 / secs.max(1e-9)
}

fn print_stats(label: &str, s: &Stats, secs: f64) {
    eprintln!("{label}: {s} dalam {:.2}s ({:.1} MB/s)", secs, mbs(s.raw_bytes as usize, secs));
}

// ------------------------------------------------------------------ bench

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn synth(n: usize) -> Vec<(String, Vec<u8>)> {
    let words = [
        "kompresi", "data", "stream", "blok", "memori", "adaptif", "rust", "library", "dan", "yang", "untuk",
        "dengan", "dari", "pada", "the", "of", "and", "compression", "buffer", "window", "entropy",
    ];
    let mut r = Rng(0x9E3779B97F4A7C15);
    let mut text = Vec::with_capacity(n + 32);
    while text.len() < n {
        text.extend_from_slice(words[(r.next() % words.len() as u64) as usize].as_bytes());
        text.push(if r.next() % 11 == 0 { b'\n' } else { b' ' });
    }
    text.truncate(n);

    let mut records = Vec::with_capacity(n + 32);
    let mut id = 1_000_000u32;
    while records.len() < n {
        id += 1 + (r.next() % 3) as u32;
        records.extend_from_slice(&id.to_le_bytes());
        records.extend_from_slice(&((r.next() % 5000) as u16).to_le_bytes());
        records.extend_from_slice(&[0, 0, 0, 0]);
        records.extend_from_slice(&(r.next() as u32).to_le_bytes());
    }
    records.truncate(n);

    let mut runs = Vec::with_capacity(n + 600);
    while runs.len() < n {
        let b = r.next() as u8;
        runs.extend(std::iter::repeat(b).take(1 + (r.next() % 400) as usize));
    }
    runs.truncate(n);

    let random: Vec<u8> = (0..n).map(|_| r.next() as u8).collect();

    let mut mixed = Vec::with_capacity(n);
    let q = n / 4;
    mixed.extend_from_slice(&text[..q]);
    mixed.extend_from_slice(&random[..q]);
    mixed.extend_from_slice(&runs[..q]);
    mixed.extend_from_slice(&records[..n - 3 * q]);

    vec![
        ("teks".into(), text),
        ("record biner".into(), records),
        ("run panjang".into(), runs),
        ("acak".into(), random),
        ("campuran".into(), mixed),
    ]
}

fn bench_one(name: &str, data: &[u8], cli: &Cli) -> Result<(), String> {
    println!("\n== {name} ({:.2} MiB) ==", data.len() as f64 / 1_048_576.0);
    println!("{:<9} {:>12} {:>8} {:>13} {:>13}  keterangan", "codec", "ukuran", "rasio", "kompres", "dekompres");
    let modes: Vec<(String, Mode)> = Codec::ALL
        .iter()
        .map(|&c| (c.name().to_string(), Mode::Fixed(c)))
        .chain(std::iter::once(("auto".to_string(), Mode::Auto)))
        .collect();
    for (label, mode) in modes {
        let mut cfg = cli.config();
        cfg.mode = mode;
        let (mut best_c, mut best_d) = (f64::MAX, f64::MAX);
        let mut packed = Vec::new();
        let mut stats = Stats::default();
        for _ in 0..cli.runs {
            let mut buf = Vec::with_capacity(data.len() / 2);
            let t = Instant::now();
            stats = compress_stream(data, &mut buf, &cfg).map_err(|e| e.to_string())?;
            best_c = best_c.min(t.elapsed().as_secs_f64());
            packed = buf;
        }
        let mut back = Vec::with_capacity(data.len());
        for _ in 0..cli.runs {
            back.clear();
            let t = Instant::now();
            decompress_stream(&packed[..], &mut back, &cli.limits()).map_err(|e| e.to_string())?;
            best_d = best_d.min(t.elapsed().as_secs_f64());
        }
        if back != data {
            return Err(format!("{name}/{label}: hasil dekompresi TIDAK identik"));
        }
        let note = if label == "auto" {
            let mut p = Vec::new();
            for id in 0..5usize {
                if stats.codec_blocks[id] > 0 {
                    p.push(format!("{} x{}", Codec::from_name(["store", "rle", "lz", "huffman", "lzh"][id]).unwrap().name(), stats.codec_blocks[id]));
                }
            }
            p.join(", ")
        } else if stats.codec_blocks[0] > 0 {
            format!("{} blok jatuh ke store", stats.codec_blocks[0])
        } else {
            String::new()
        };
        println!(
            "{:<9} {:>12} {:>7.1}% {:>8.1} MB/s {:>8.1} MB/s  {}",
            label,
            packed.len(),
            100.0 * packed.len() as f64 / data.len().max(1) as f64,
            mbs(data.len(), best_c),
            mbs(data.len(), best_d),
            note
        );
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let (cmd, cli) = parse()?;
    match cmd.as_str() {
        "c" | "compress" => {
            let input = cli.pos.first().ok_or(USAGE)?;
            let out = out_path(&cli, input, true);
            let r = open_in(input)?;
            let t = Instant::now();
            let s = publish(out.as_ref(), |w| compress_stream(r, w, &cli.config())).map_err(|e| e.to_string())?;
            print_stats(&format!("{input}{}", out.map(|p| format!(" -> {}", p.display())).unwrap_or_default()), &s, t.elapsed().as_secs_f64());
        }
        "d" | "decompress" => {
            let input = cli.pos.first().ok_or(USAGE)?;
            let out = out_path(&cli, input, false);
            let r = open_in(input)?;
            let t = Instant::now();
            let s = publish(out.as_ref(), |w| decode_file(r, w, &cli.limits())).map_err(|e| e.to_string())?;
            print_stats(input, &s, t.elapsed().as_secs_f64());
        }
        "info" => {
            let input = cli.pos.first().ok_or(USAGE)?;
            let r = open_in(input)?;
            let t = Instant::now();
            let s = decode_file(r, io::sink(), &cli.limits()).map_err(|e| e.to_string())?;
            println!("{input}: OK (stream valid, checksum diverifikasi bila ada)\n  {s}");
            println!("  {:<8} {:>7} {:>14} {:>14} {:>8}", "codec", "blok", "asli", "payload", "rasio");
            for id in 0..5usize {
                if s.codec_blocks[id] > 0 {
                    let name = ["store", "rle", "lz", "huffman", "lzh"][id];
                    println!(
                        "  {:<8} {:>7} {:>14} {:>14} {:>7.1}%",
                        name, s.codec_blocks[id], s.codec_raw[id], s.codec_payload[id],
                        100.0 * s.codec_payload[id] as f64 / s.codec_raw[id] as f64
                    );
                }
            }
            eprintln!("  diverifikasi dalam {:.2}s", t.elapsed().as_secs_f64());
        }
        "bench" => {
            if cli.pos.is_empty() {
                for (name, data) in synth(cli.size) {
                    bench_one(&name, &data, &cli)?;
                }
            } else {
                for p in &cli.pos {
                    let data = std::fs::read(p).map_err(|e| format!("{p}: {e}"))?;
                    bench_one(p, &data, &cli)?;
                }
            }
        }
        "help" | "-h" | "--help" => print!("{USAGE}"),
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
