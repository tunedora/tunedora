// 일회용 측정기: 공유 메모리 + 이벤트 2개로 다른 프로세스와 블록 하나를 주고받는 시간.
use std::{env, ffi::c_void, process::{Child, Command}, ptr::null_mut, sync::{Arc, atomic::{AtomicBool, Ordering}}, thread, time::{Duration, Instant}};
type H = *mut c_void;
#[link(name = "kernel32")]
extern "system" {
    fn CreateFileMappingW(f: H, a: *mut c_void, p: u32, hi: u32, lo: u32, n: *const u16) -> H;
    fn MapViewOfFile(h: H, acc: u32, hi: u32, lo: u32, n: usize) -> *mut c_void;
    fn CreateEventW(a: *mut c_void, manual: i32, init: i32, n: *const u16) -> H;
    fn SetEvent(h: H) -> i32;
    fn WaitForSingleObject(h: H, ms: u32) -> u32;
    fn CreateWaitableTimerExW(a: *mut c_void, n: *const u16, flags: u32, acc: u32) -> H;
    fn SetWaitableTimer(h: H, due: *const i64, period: i32, f: *mut c_void, arg: *mut c_void, resume: i32) -> i32;
}
#[link(name = "avrt")]
extern "system" {
    fn AvSetMmThreadCharacteristicsW(n: *const u16, idx: *mut u32) -> H;
    fn AvSetMmThreadPriority(h: H, p: i32) -> i32;
}
fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
const SZ: usize = 64 * 1024;
struct Ch { mem: *mut f32, go: H, done: H }
unsafe fn open(tag: &str) -> Ch {
    let m = CreateFileMappingW(-1isize as H, null_mut(), 4, 0, SZ as u32, w(&format!("Local\\tdprobe-m-{tag}")).as_ptr());
    let mem = MapViewOfFile(m, 0xF001F, 0, 0, SZ) as *mut f32;
    let go = CreateEventW(null_mut(), 0, 0, w(&format!("Local\\tdprobe-g-{tag}")).as_ptr());
    let done = CreateEventW(null_mut(), 0, 0, w(&format!("Local\\tdprobe-d-{tag}")).as_ptr());
    assert!(!mem.is_null() && !go.is_null() && !done.is_null());
    Ch { mem, go, done }
}
unsafe fn pro_audio() -> bool {
    let mut i = 0u32;
    let h = AvSetMmThreadCharacteristicsW(w("Pro Audio").as_ptr(), &mut i);
    if h.is_null() { return false; }
    AvSetMmThreadPriority(h, 2) != 0
}
// 출력은 앞에서 4096번째부터. mem[0]은 샘플 수(0이면 끝)
unsafe fn child(tag: &str) {
    let c = open(tag); pro_audio();
    SetEvent(c.done);
    loop {
        if WaitForSingleObject(c.go, 5000) != 0 { return; } // 부모가 사라지면 5초 뒤 스스로 끝난다
        let n = *c.mem as usize; if n == 0 { return; }
        for i in 0..n * 2 { *c.mem.add(4096 + i) = *c.mem.add(16 + i) * 0.5; }
        SetEvent(c.done);
    }
}
fn pct(v: &mut Vec<f64>, p: f64) -> f64 { v.sort_by(|a, b| a.partial_cmp(b).unwrap()); v[(((v.len() - 1) as f64) * p).round() as usize] }
unsafe fn run(n: usize, k: usize, par: bool, busy: usize, secs: f64) {
    let pid = std::process::id();
    let exe = env::current_exe().unwrap();
    let tags: Vec<String> = (0..k).map(|i| format!("{pid}-{n}-{k}-{par}-{busy}-{i}")).collect();
    let chs: Vec<Ch> = tags.iter().map(|t| open(t)).collect();
    let mut kids: Vec<Child> = tags.iter().map(|t| Command::new(&exe).args(["child", t]).spawn().unwrap()).collect();
    for c in &chs { assert_eq!(WaitForSingleObject(c.done, 5000), 0); }
    let stop = Arc::new(AtomicBool::new(false));
    let bs: Vec<_> = (0..busy).map(|_| { let s = stop.clone(); thread::spawn(move || { let mut x = 1.0f64; while !s.load(Ordering::Relaxed) { for _ in 0..1000 { x = (x * 1.0001).sin() + 1.0; } } std::hint::black_box(x); }) }).collect();
    let period = Duration::from_secs_f64(n as f64 / 48000.0);
    let blocks = (secs / period.as_secs_f64()) as usize;
    let timer = CreateWaitableTimerExW(null_mut(), null_mut(), 2, 0x1F0003);
    let src = vec![0.25f32; n * 2]; let mut out = vec![0f32; n * 2];
    let (mut tot, mut one) = (Vec::with_capacity(blocks), Vec::with_capacity(blocks * k));
    let mut next = Instant::now() + period; let mut lost = 0;
    for b in 0..blocks + 200 {
        let now = Instant::now();
        if next > now { let due = -((next - now).as_nanos() as i64 / 100); SetWaitableTimer(timer, &due, 0, null_mut(), null_mut(), 0); WaitForSingleObject(timer, 1000); }
        next += period;
        let t0 = Instant::now();
        let put = |c: &Ch| { *c.mem = n as f32; std::ptr::copy_nonoverlapping(src.as_ptr(), c.mem.add(16), n * 2); SetEvent(c.go); };
        if par { for c in &chs { put(c); } }
        for c in &chs {
            let t = Instant::now();
            if !par { put(c); }
            if WaitForSingleObject(c.done, 1000) != 0 { lost += 1; }
            std::ptr::copy_nonoverlapping(c.mem.add(4096), out.as_mut_ptr(), n * 2);
            if b >= 200 && !par { one.push(t.elapsed().as_secs_f64() * 1e6); }
        }
        if b >= 200 { tot.push(t0.elapsed().as_secs_f64() * 1e6); }
    }
    assert_eq!(out[0], 0.125);
    stop.store(true, Ordering::Relaxed); for b in bs { b.join().unwrap(); }
    for c in &chs { *c.mem = 0.0; SetEvent(c.go); } for k in &mut kids { k.wait().unwrap(); }
    let p = period.as_secs_f64() * 1e6; let len = tot.len();
    let (a, b, c, m) = (pct(&mut tot, 0.5), pct(&mut tot, 0.99), pct(&mut tot, 0.999), pct(&mut tot, 1.0));
    let o = if one.is_empty() { String::new() } else { format!(" | 1회 p50 {:.0} p99.9 {:.0}", pct(&mut one, 0.5), pct(&mut one, 0.999)) };
    println!("{n:>3}샘플 {k:>2}개 {} 바쁜스레드{busy:>2} | 블록합 p50 {a:>5.0} p99 {b:>5.0} p99.9 {c:>5.0} 최악 {m:>5.0}us | p99.9={:.0}% 최악={:.0}% (블록 {p:.0}us, {len}개, 유실 {lost}){o}", if par { "동시" } else { "차례" }, c / p * 100.0, m / p * 100.0);
}
fn main() { unsafe {
    let a: Vec<String> = env::args().collect();
    if a.len() > 2 && a[1] == "child" { child(&a[2]); return; }
    let secs: f64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(2.0);
    let cores = thread::available_parallelism().unwrap().get();
    println!("논리 코어 {cores}, 부모 Pro Audio 우선순위 {}", pro_audio());
    for (n, k, par, busy) in [(256, 1, false, 0), (256, 8, false, 0), (256, 32, false, 0), (256, 32, true, 0), (128, 8, false, 0), (64, 8, false, 0), (256, 8, false, cores / 2), (256, 32, true, cores / 2)] { run(n, k, par, busy, secs); }
} }
