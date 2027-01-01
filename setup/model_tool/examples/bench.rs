//! Benchmark and verification harness for `leptoskit_model_tool`.
//!
//! Measures cold first launch, warm latency (`cube` and `stone`), concurrent
//! multi-job throughput (8, 32, and 128 jobs), peak process-tree RSS, and
//! deterministic SHA-256 output across repeated runs.

use std::{
	collections::{HashMap, HashSet},
	env,
	fmt::Write as _,
	fs::{self, File},
	io::{self, BufReader, Read},
	path::{Path, PathBuf},
	process::{self, Command, Stdio},
	sync::{
		Arc, Barrier,
		atomic::{AtomicBool, AtomicU64, Ordering},
	},
	thread,
	time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;

const MAX_DIR_ATTEMPTS: usize = 1024;
const DEFAULT_WARMUPS: usize = 3;
const DEFAULT_REPS: usize = 30;
const BASE_SEED: u32 = 13;
const PAGE_BYTES: u64 = 4096;
const BYTES_PER_KIB: u64 = 1024;
const BYTES_PER_MIB: f64 = 1024.0 * 1024.0;
const MS_PER_SEC: f64 = 1000.0;
const PROC_STAT_BUF: usize = 512;
const STAT_RSS_SKIP: usize = 19;
const SINGLE_MONITOR_MS: u64 = 5;
const BATCH_MONITOR_MS: u64 = 20;
const SHA_BLOCK_BYTES: usize = 64;
const SHA_PAD_OFFSET: usize = 56;
const SHA_ROUNDS: usize = 64;

const EXPORT_FILES: [&str; 5] = [
	"beach_stone.glb",
	"beach_stone_lod1.glb",
	"beach_stone_colour.ktx2",
	"beach_stone_normal.ktx2",
	"prop_visibility.ktx2",
];

const SHA256_INIT: [u32; 8] = [
	0x6a09_e667,
	0xbb67_ae85,
	0x3c6e_f372,
	0xa54f_f53a,
	0x510e_527f,
	0x9b05_688c,
	0x1f83_d9ab,
	0x5be0_cd19,
];

#[rustfmt::skip]
const SHA256_K: [u32; SHA_ROUNDS] = [
	0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5, 0x3956_c25b, 0x59f1_11f1, 0x923f_82a4, 0xab1c_5ed5,
	0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3, 0x72be_5d74, 0x80de_b1fe, 0x9bdc_06a7, 0xc19b_f174,
	0xe49b_69c1, 0xefbe_4786, 0x0fc1_9dc6, 0x240c_a1cc, 0x2de9_2c6f, 0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da,
	0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7, 0xc6e0_0bf3, 0xd5a7_9147, 0x06ca_6351, 0x1429_2967,
	0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc, 0x5338_0d13, 0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85,
	0xa2bf_e8a1, 0xa81a_664b, 0xc24b_8b70, 0xc76c_51a3, 0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070,
	0x19a4_c116, 0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5, 0x391c_0cb3, 0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3,
	0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208, 0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7, 0xc671_78f2,
];

struct TempDir(PathBuf);

fn try_create_dir(path: &Path) -> Result<bool> {
	match fs::create_dir(path) {
		Ok(()) => Ok(true),
		Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Ok(false),
		Err(err) => Err(err.to_string()),
	}
}

impl TempDir {
	fn new() -> Result<Self> {
		static SEQ: AtomicU64 = AtomicU64::new(0);
		let pid = process::id();
		let base = env::temp_dir();

		for _ in 0..MAX_DIR_ATTEMPTS {
			let seq = SEQ.fetch_add(1, Ordering::Relaxed);
			let path = base.join(format!("lk-model-bench-{pid}-{seq}"));

			if try_create_dir(&path)? {
				return Ok(Self(path));
			}
		}

		Err("failed to create temp directory".to_owned())
	}

	fn path(&self) -> &Path {
		&self.0
	}
}

impl Drop for TempDir {
	fn drop(&mut self) {
		let _ = fs::remove_dir_all(&self.0);
	}
}

struct Config {
	bins: Vec<(String, PathBuf)>,
	warmups: usize,
	reps: usize,
	cells: Vec<String>,
	expected_hashes: Option<PathBuf>,
	write_hashes: Option<PathBuf>,
}

fn parse_args() -> Result<Config> {
	let mut args = env::args().skip(1);
	let first = args.next().ok_or_else(|| {
		"usage: bench <tool_bin> [--compare <after_bin>] [--warmups N] [--reps N] [--cells LIST] [--check-hashes FILE] [--write-hashes FILE]".to_owned()
	})?;
	let mut bins = vec![("target".to_owned(), PathBuf::from(first))];
	let mut warmups = DEFAULT_WARMUPS;
	let mut reps = DEFAULT_REPS;
	let mut cells = vec![
		"cube".to_owned(),
		"stone".to_owned(),
		"8".to_owned(),
		"32".to_owned(),
		"128".to_owned(),
	];
	let mut expected_hashes = None;
	let mut write_hashes = None;

	while let Some(flag) = args.next() {
		match flag.as_str() {
			"--compare" => {
				"before".clone_into(&mut bins[0].0);
				let after = args.next().ok_or("--compare path")?;
				bins.push(("after".to_owned(), PathBuf::from(after)));
			}
			"--warmups" => {
				let val = args.next().ok_or("--warmups value")?;
				warmups = val.parse().map_err(|e| format!("bad --warmups: {e}"))?;
			}
			"--reps" => {
				let val = args.next().ok_or("--reps value")?;
				reps = val.parse().map_err(|e| format!("bad --reps: {e}"))?;
			}
			"--cells" => {
				let raw = args.next().ok_or("--cells value")?;
				cells = raw.split(',').map(str::to_owned).collect();
			}
			"--check-hashes" => {
				expected_hashes = Some(PathBuf::from(args.next().ok_or("--check-hashes path")?));
			}
			"--write-hashes" => {
				write_hashes = Some(PathBuf::from(args.next().ok_or("--write-hashes path")?));
			}
			other => return Err(format!("unknown argument: {other}")),
		}
	}

	Ok(Config {
		bins,
		warmups,
		reps,
		cells,
		expected_hashes,
		write_hashes,
	})
}

fn load_avg() -> String {
	fs::read_to_string("/proc/loadavg").map_or_else(
		|_| "unknown".to_owned(),
		|text| {
			text.split_whitespace()
				.take(3)
				.collect::<Vec<_>>()
				.join(" ")
		},
	)
}

fn sha256_compress(state: &mut [u32; 8], block: &[u8; SHA_BLOCK_BYTES]) {
	let mut words = [0_u32; SHA_ROUNDS];

	for (idx, word) in block.as_chunks::<4>().0.iter().enumerate() {
		words[idx] = u32::from_be_bytes(*word);
	}

	for idx in 16..SHA_ROUNDS {
		let sigma0 = words[idx - 15].rotate_right(7)
			^ words[idx - 15].rotate_right(18)
			^ (words[idx - 15] >> 3);
		let sigma1 = words[idx - 2].rotate_right(17)
			^ words[idx - 2].rotate_right(19)
			^ (words[idx - 2] >> 10);
		words[idx] = words[idx - 16]
			.wrapping_add(sigma0)
			.wrapping_add(words[idx - 7])
			.wrapping_add(sigma1);
	}

	let mut acc = *state;

	for idx in 0..SHA_ROUNDS {
		let sigma1 = acc[4].rotate_right(6) ^ acc[4].rotate_right(11) ^ acc[4].rotate_right(25);
		let choose = (acc[4] & acc[5]) ^ ((!acc[4]) & acc[6]);
		let temp1 = acc[7]
			.wrapping_add(sigma1)
			.wrapping_add(choose)
			.wrapping_add(SHA256_K[idx])
			.wrapping_add(words[idx]);
		let sigma0 = acc[0].rotate_right(2) ^ acc[0].rotate_right(13) ^ acc[0].rotate_right(22);
		let maj = (acc[0] & acc[1]) ^ (acc[0] & acc[2]) ^ (acc[1] & acc[2]);
		let temp2 = sigma0.wrapping_add(maj);

		acc[7] = acc[6];
		acc[6] = acc[5];
		acc[5] = acc[4];
		acc[4] = acc[3].wrapping_add(temp1);
		acc[3] = acc[2];
		acc[2] = acc[1];
		acc[1] = acc[0];
		acc[0] = temp1.wrapping_add(temp2);
	}

	for (dst, add) in state.iter_mut().zip(acc) {
		*dst = dst.wrapping_add(add);
	}
}

fn sha256_file(path: &Path) -> Result<String> {
	let mut state = SHA256_INIT;
	let mut data = Vec::new();
	let file = File::open(path).map_err(|err| format!("{}: {err}", path.display()))?;
	BufReader::new(file)
		.read_to_end(&mut data)
		.map_err(|err| err.to_string())?;

	let bit_len = (data.len() as u64) * 8;
	data.push(0x80);

	while data.len() % SHA_BLOCK_BYTES != SHA_PAD_OFFSET {
		data.push(0);
	}

	data.extend_from_slice(&bit_len.to_be_bytes());

	for block in data.as_chunks::<SHA_BLOCK_BYTES>().0 {
		sha256_compress(&mut state, block);
	}

	let mut hex = String::with_capacity(SHA_BLOCK_BYTES);

	for word in state {
		let _ = write!(&mut hex, "{word:08x}");
	}

	Ok(hex)
}

fn hash_export_dir(dir: &Path) -> Result<Vec<(String, String)>> {
	let mut out = Vec::with_capacity(EXPORT_FILES.len());

	for file in EXPORT_FILES {
		out.push((file.to_owned(), sha256_file(&dir.join(file))?));
	}

	Ok(out)
}

fn format_manifest(hashes: &[(String, String)]) -> String {
	let mut text = String::new();

	for (name, digest) in hashes {
		println!("{digest}  {name}");
		text.push_str(digest);
		text.push_str("  ");
		text.push_str(name);
		text.push('\n');
	}

	text
}

// Runs each binary twice and checks determinism, cross-binary equality, and baseline manifest.
fn verify_hashes(cfg: &Config) -> Result<()> {
	let mut reference: Option<String> = None;

	for (label, bin) in &cfg.bins {
		let root = TempDir::new()?;
		let first = root.path().join("a");
		let second = root.path().join("b");
		run_stone(bin, &first, None)?;
		run_stone(bin, &second, None)?;

		let hashes_a = hash_export_dir(&first)?;
		let hashes_b = hash_export_dir(&second)?;

		if hashes_a != hashes_b {
			return Err(format!(
				"{label}: two default runs produced different hashes"
			));
		}

		println!("=== SHA-256 [{label}] (two runs match) ===");
		let text = format_manifest(&hashes_a);

		if let Some(prev) = &reference {
			if prev != &text {
				return Err(format!(
					"SHA-256 mismatch between compared binaries at {label}"
				));
			}
		} else {
			reference = Some(text.clone());

			if let Some(path) = &cfg.write_hashes {
				fs::write(path, &text).map_err(|err| err.to_string())?;
			}
		}

		if let Some(path) = &cfg.expected_hashes {
			let expected = fs::read_to_string(path).map_err(|err| err.to_string())?;

			if expected.trim() != text.trim() {
				return Err(format!(
					"{label}: SHA-256 mismatch against baseline {}",
					path.display()
				));
			}

			println!("[{label}] Matches baseline SHA-256 manifest: OK");
		}
	}

	Ok(())
}

fn parse_proc_stat(buf: &[u8]) -> Option<(u32, u64)> {
	let rparen = buf.iter().rposition(|&byte| byte == b')')?;
	let rest = std::str::from_utf8(buf.get(rparen + 2..)?).ok()?;
	let mut fields = rest.split_ascii_whitespace();
	let ppid: u32 = fields.nth(1)?.parse().ok()?;
	let rss_pages: u64 = fields.nth(STAT_RSS_SKIP)?.parse().ok()?;

	Some((ppid, rss_pages))
}

fn read_proc_entry(entry: &fs::DirEntry, buf: &mut [u8; PROC_STAT_BUF]) -> Option<(u32, u32, u64)> {
	let file_name = entry.file_name();
	let name = file_name.to_str()?;

	if !name.bytes().all(|byte| byte.is_ascii_digit()) {
		return None;
	}

	let pid = name.parse::<u32>().ok()?;
	let mut file = File::open(entry.path().join("stat")).ok()?;
	let count = file.read(buf).ok()?;
	let (parent_pid, rss_pages) = parse_proc_stat(&buf[..count])?;

	Some((pid, parent_pid, rss_pages * PAGE_BYTES))
}

// Walks `/proc/<pid>/stat` to sum resident memory of all descendants of `root_pid`.
fn sample_descendant_rss_bytes(root_pid: u32, buf: &mut [u8; PROC_STAT_BUF]) -> u64 {
	let Ok(entries) = fs::read_dir("/proc") else {
		return 0;
	};
	let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
	let mut rss_by_pid: HashMap<u32, u64> = HashMap::new();

	for entry in entries.flatten() {
		if let Some((pid, ppid, bytes)) = read_proc_entry(&entry, buf) {
			children.entry(ppid).or_default().push(pid);
			rss_by_pid.insert(pid, bytes);
		}
	}

	let mut total = 0_u64;
	let mut seen = HashSet::new();
	let mut stack = children.remove(&root_pid).unwrap_or_default();

	while let Some(pid) = stack.pop() {
		if !seen.insert(pid) {
			continue;
		}

		if let Some(&bytes) = rss_by_pid.get(&pid) {
			total = total.saturating_add(bytes);
		}

		if let Some(kids) = children.remove(&pid) {
			stack.extend(kids);
		}
	}

	total
}

struct TreeRssMonitor {
	stop: Arc<AtomicBool>,
	peak: Arc<AtomicU64>,
	handle: Option<thread::JoinHandle<()>>,
}

impl TreeRssMonitor {
	fn start(interval_ms: u64) -> Self {
		let root_pid = process::id();
		let stop = Arc::new(AtomicBool::new(false));
		let peak = Arc::new(AtomicU64::new(0));
		let stop_c = Arc::clone(&stop);
		let peak_c = Arc::clone(&peak);
		let handle = thread::spawn(move || {
			let mut buf = [0_u8; PROC_STAT_BUF];

			while !stop_c.load(Ordering::Relaxed) {
				let bytes = sample_descendant_rss_bytes(root_pid, &mut buf);
				peak_c.fetch_max(bytes, Ordering::Relaxed);
				thread::sleep(Duration::from_millis(interval_ms));
			}
		});

		Self {
			stop,
			peak,
			handle: Some(handle),
		}
	}

	fn finish(mut self) -> u64 {
		self.stop.store(true, Ordering::Relaxed);

		if let Some(handle) = self.handle.take() {
			let _ = handle.join();
		}

		self.peak.load(Ordering::Relaxed)
	}
}

fn run_cube(bin: &Path) -> Result<Duration> {
	let start = Instant::now();
	let status = Command::new(bin)
		.arg("cube")
		.stdout(Stdio::null())
		.stderr(Stdio::inherit())
		.status()
		.map_err(|err| format!("spawn {} cube: {err}", bin.display()))?;

	if !status.success() {
		return Err(format!("cube exited with {status}"));
	}

	Ok(start.elapsed())
}

fn run_stone(bin: &Path, out: &Path, seed: Option<u32>) -> Result<Duration> {
	let start = Instant::now();
	let mut cmd = Command::new(bin);
	cmd.arg("stone").arg(out);

	if let Some(seed) = seed {
		cmd.arg(seed.to_string());
	}

	let status = cmd
		.stdout(Stdio::null())
		.stderr(Stdio::inherit())
		.status()
		.map_err(|err| format!("spawn {} stone: {err}", bin.display()))?;

	if !status.success() {
		return Err(format!("stone exited with {status}"));
	}

	Ok(start.elapsed())
}

fn kernel_max_rss_bytes(bin: &Path, args: &[&str]) -> Result<u64> {
	let output = Command::new("/usr/bin/time")
		.arg("-f")
		.arg("%M")
		.arg(bin)
		.args(args)
		.stdout(Stdio::null())
		.stderr(Stdio::piped())
		.output()
		.map_err(|err| err.to_string())?;

	if !output.status.success() {
		return Err("timed command failed".to_owned());
	}

	let stderr = String::from_utf8_lossy(&output.stderr);
	let kilobytes: u64 = stderr
		.lines()
		.last()
		.ok_or("missing /usr/bin/time output")?
		.trim()
		.parse()
		.map_err(|err| format!("parse /usr/bin/time: {err}"))?;

	Ok(kilobytes * BYTES_PER_KIB)
}

fn percentile_ms(samples: &[Duration], pct: f64) -> f64 {
	let mut sorted: Vec<f64> = samples
		.iter()
		.map(|dur| dur.as_secs_f64() * MS_PER_SEC)
		.collect();
	sorted.sort_by(f64::total_cmp);

	if sorted.is_empty() {
		return 0.0;
	}

	let idx = ((sorted.len() - 1) as f64 * pct).round() as usize;

	sorted[idx.min(sorted.len() - 1)]
}

fn mib(bytes: u64) -> f64 {
	bytes as f64 / BYTES_PER_MIB
}

fn bench_cube(cfg: &Config) -> Result<()> {
	let tmp = TempDir::new()?;
	let load_before = load_avg();
	let count = cfg.bins.len();
	let mut colds = vec![Duration::ZERO; count];
	let mut rss = vec![0_u64; count];
	let mut samples = vec![Vec::with_capacity(cfg.reps); count];

	for (idx, (label, bin)) in cfg.bins.iter().enumerate() {
		let fresh_bin = tmp.path().join(format!("fresh_cube_{label}"));
		fs::copy(bin, &fresh_bin).map_err(|err| err.to_string())?;
		colds[idx] = run_cube(&fresh_bin)?;
		rss[idx] = kernel_max_rss_bytes(&fresh_bin, &["cube"])?;
	}

	for _ in 0..cfg.warmups {
		for (_, bin) in &cfg.bins {
			run_cube(bin)?;
		}
	}

	for rep in 0..cfg.reps {
		for offset in 0..count {
			let idx = (rep + offset) % count;
			samples[idx].push(run_cube(&cfg.bins[idx].1)?);
		}
	}

	let load_after = load_avg();

	for (idx, (label, _)) in cfg.bins.iter().enumerate() {
		println!(
			"CELL cube [{label}] | cold={:.2}ms | warm min={:.2}ms median={:.2}ms p95={:.2}ms max={:.2}ms | peak_rss={:.2}MiB | load=[{load_before} -> {load_after}]",
			colds[idx].as_secs_f64() * MS_PER_SEC,
			percentile_ms(&samples[idx], 0.0),
			percentile_ms(&samples[idx], 0.5),
			percentile_ms(&samples[idx], 0.95),
			percentile_ms(&samples[idx], 1.0),
			mib(rss[idx]),
		);
	}

	Ok(())
}

fn bench_stone(cfg: &Config) -> Result<()> {
	let tmp = TempDir::new()?;
	let load_before = load_avg();
	let count = cfg.bins.len();
	let mut colds = vec![Duration::ZERO; count];
	let mut peak_tree = vec![0_u64; count];
	let mut single_rss = vec![0_u64; count];
	let mut samples = vec![Vec::with_capacity(cfg.reps); count];

	for (idx, (label, bin)) in cfg.bins.iter().enumerate() {
		let fresh_bin = tmp.path().join(format!("fresh_stone_{label}"));
		fs::copy(bin, &fresh_bin).map_err(|err| err.to_string())?;
		let cold_out = tmp.path().join(format!("cold_{label}"));
		let monitor = TreeRssMonitor::start(SINGLE_MONITOR_MS);
		colds[idx] = run_stone(&fresh_bin, &cold_out, None)?;
		peak_tree[idx] = peak_tree[idx].max(monitor.finish());
		let _ = fs::remove_dir_all(&cold_out);

		let rss_out = tmp.path().join(format!("rss_{label}"));
		single_rss[idx] = kernel_max_rss_bytes(&fresh_bin, &["stone", &rss_out.to_string_lossy()])?;
		peak_tree[idx] = peak_tree[idx].max(single_rss[idx]);
		let _ = fs::remove_dir_all(&rss_out);
	}

	for warmup in 0..cfg.warmups {
		for (idx, (_, bin)) in cfg.bins.iter().enumerate() {
			let out = tmp.path().join(format!("warm_{warmup}_{idx}"));
			run_stone(bin, &out, None)?;
			let _ = fs::remove_dir_all(&out);
		}
	}

	for rep in 0..cfg.reps {
		for offset in 0..count {
			let idx = (rep + offset) % count;
			let out = tmp.path().join(format!("rep_{rep}_{idx}"));
			let monitor = TreeRssMonitor::start(SINGLE_MONITOR_MS);
			let elapsed = run_stone(&cfg.bins[idx].1, &out, None)?;
			peak_tree[idx] = peak_tree[idx].max(monitor.finish());
			samples[idx].push(elapsed);
			let _ = fs::remove_dir_all(&out);
		}
	}

	let load_after = load_avg();

	for (idx, (label, _)) in cfg.bins.iter().enumerate() {
		println!(
			"CELL stone [{label}] | cold={:.2}ms | warm min={:.2}ms median={:.2}ms p95={:.2}ms max={:.2}ms | peak_tree_rss={:.2}MiB (single_proc={:.2}MiB) | load=[{load_before} -> {load_after}]",
			colds[idx].as_secs_f64() * MS_PER_SEC,
			percentile_ms(&samples[idx], 0.0),
			percentile_ms(&samples[idx], 0.5),
			percentile_ms(&samples[idx], 0.95),
			percentile_ms(&samples[idx], 1.0),
			mib(peak_tree[idx]),
			mib(single_rss[idx]),
		);
	}

	Ok(())
}

fn run_batch(bin: &Path, jobs: usize, root: &Path) -> Result<(Duration, Vec<Duration>, u64)> {
	let barrier = Arc::new(Barrier::new(jobs + 1));
	let monitor = TreeRssMonitor::start(BATCH_MONITOR_MS);
	let mut handles = Vec::with_capacity(jobs);

	for idx in 0..jobs {
		let bin = bin.to_path_buf();
		let out = root.join(format!("job_{idx}"));
		let seed = BASE_SEED + idx as u32;
		let barrier = Arc::clone(&barrier);
		handles.push(thread::spawn(move || -> Result<Duration> {
			barrier.wait();
			run_stone(&bin, &out, Some(seed))
		}));
	}

	let start = Instant::now();
	barrier.wait();
	let mut job_times = Vec::with_capacity(jobs);

	for handle in handles {
		let elapsed = handle
			.join()
			.map_err(|_| "worker thread panicked".to_owned())??;
		job_times.push(elapsed);
	}

	let makespan = start.elapsed();
	let peak_rss = monitor.finish();

	Ok((makespan, job_times, peak_rss))
}

fn bench_concurrent(cfg: &Config, jobs: usize) -> Result<()> {
	let tmp = TempDir::new()?;
	let load_before = load_avg();
	let count = cfg.bins.len();
	let mut makespans = vec![Vec::with_capacity(cfg.reps); count];
	let mut all_jobs = vec![Vec::with_capacity(cfg.reps * jobs); count];
	let mut peak_tree = vec![0_u64; count];

	for warmup in 0..cfg.warmups {
		for (idx, (_, bin)) in cfg.bins.iter().enumerate() {
			let batch_dir = tmp.path().join(format!("w_{warmup}_{idx}"));
			fs::create_dir_all(&batch_dir).map_err(|err| err.to_string())?;
			let _ = run_batch(bin, jobs, &batch_dir)?;
			let _ = fs::remove_dir_all(&batch_dir);
		}
	}

	for rep in 0..cfg.reps {
		for offset in 0..count {
			let idx = (rep + offset) % count;
			let batch_dir = tmp.path().join(format!("r_{rep}_{idx}"));
			fs::create_dir_all(&batch_dir).map_err(|err| err.to_string())?;
			let (makespan, job_times, rss) = run_batch(&cfg.bins[idx].1, jobs, &batch_dir)?;
			makespans[idx].push(makespan);
			all_jobs[idx].extend(job_times);
			peak_tree[idx] = peak_tree[idx].max(rss);
			let _ = fs::remove_dir_all(&batch_dir);
		}
	}

	let load_after = load_avg();

	for (idx, (label, _)) in cfg.bins.iter().enumerate() {
		let med_ms = percentile_ms(&makespans[idx], 0.5);
		let p95_ms = percentile_ms(&makespans[idx], 0.95);
		let med_jps = jobs as f64 / (med_ms / MS_PER_SEC);
		let p95_jps = jobs as f64 / (p95_ms / MS_PER_SEC);
		println!(
			"CELL jobs={jobs} [{label}] | makespan median={med_ms:.2}ms p95={p95_ms:.2}ms | throughput median={med_jps:.2} jobs/s p95={p95_jps:.2} jobs/s | per_job median={:.2}ms p95={:.2}ms | peak_tree_rss={:.2}MiB | load=[{load_before} -> {load_after}]",
			percentile_ms(&all_jobs[idx], 0.5),
			percentile_ms(&all_jobs[idx], 0.95),
			mib(peak_tree[idx]),
		);
	}

	Ok(())
}

fn main() -> Result<()> {
	let cfg = parse_args()?;
	verify_hashes(&cfg)?;

	for cell in &cfg.cells {
		match cell.as_str() {
			"cube" => bench_cube(&cfg)?,
			"stone" => bench_stone(&cfg)?,
			num => {
				let jobs: usize = num.parse().map_err(|_| format!("unknown cell {num}"))?;
				bench_concurrent(&cfg, jobs)?;
			}
		}
	}

	Ok(())
}
