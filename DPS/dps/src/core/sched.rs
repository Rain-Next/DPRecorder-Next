//! 大小核（big.LITTLE / 1+4+3 等异构拓扑）调度。
//!
//! 安卓旗舰 SoC 往往是「1 个超大核 + 3~4 个大核 + 2~4 个小核」，Linux CFS 默认把
//! 所有线程一视同仁地摊到全部核心上：渲染线程会被迁到小核导致掉帧，音视频转换/
//! 噪域栅格化又和小核上的 IO、混音抢大核。这里按 `/sys/devices/system/cpu` 的
//! `cpufreq/scaling_max_freq` 自动分组，再按角色绑核 + 调 nice：
//!
//! - [`Role::Render`]：GL 主循环 / 渲染帧线程 → 独占最高频核心（prime），高优先级；
//! - [`Role::Compute`]：rayon 计算线程池（噪域栅格化、谱面扫描） → 大核集群；
//! - [`Role::Io`]：MediaCodec 喂帧、音频混音、文件 IO → 小核，低优先级；
//! - [`pin_core`]：导出管线的每个转换 worker 单独钉在一颗大核上，避免互相抢占缓存。
//!
//! 所有 `sched_setaffinity` / `setpriority` 失败都只是降级为系统默认调度，绝不 panic：
//! 部分 ROM 的 cpuset / SELinux 会限制普通 app 绑核。桌面端（无 sysfs 频率或权限不足）
//! 同样安全退化。

use once_cell::sync::Lazy;
use std::collections::BTreeMap;

/// 线程角色，值与 Kotlin 侧 `NativeEngine.SchedRole` 一一对应。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum Role {
    /// GL / 渲染主循环：最高频核心，最高优先级。
    Render = 0,
    /// CPU 密集计算（rayon、帧转换）：大核集群。
    Compute = 1,
    /// 编码喂帧、音频混音、文件 IO：小核 + 低优先级。
    Io = 2,
}

impl Role {
    pub fn from_i32(v: i32) -> Option<Self> {
        match v {
            0 => Some(Role::Render),
            1 => Some(Role::Compute),
            2 => Some(Role::Io),
            _ => None,
        }
    }

    pub fn nice(self) -> i32 {
        match self {
            Role::Render => -8,
            Role::Compute => -4,
            Role::Io => 4,
        }
    }
}

/// 从 sysfs 读出来的 CPU 集群划分。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Topology {
    /// 所有在线核心。
    pub all: Vec<usize>,
    /// 最高频的那一组核心（如骁龙 8 Gen 2 的 cpu7）。
    pub prime: Vec<usize>,
    /// 大核集群（含 prime）。
    pub big: Vec<usize>,
    /// 大核里除 prime 外的核心；并行 worker 优先分摊在这里。
    pub big_non_prime: Vec<usize>,
    /// 小核集群。
    pub little: Vec<usize>,
    /// 全机最大 / 最小 `scaling_max_freq`（kHz），仅作诊断。
    pub max_freq: u64,
    pub min_freq: u64,
}

impl Topology {
    /// 该角色应该绑定哪些核心。`None` 表示不绑核，交给系统调度。
    pub fn cores_for(&self, role: Role) -> Option<&[usize]> {
        match role {
            Role::Render => {
                if !self.prime.is_empty() {
                    Some(&self.prime)
                } else if !self.big.is_empty() {
                    Some(&self.big)
                } else {
                    None
                }
            }
            Role::Compute => {
                if self.big_non_prime.len() >= 2 {
                    Some(&self.big_non_prime)
                } else if !self.big.is_empty() {
                    Some(&self.big)
                } else {
                    None
                }
            }
            Role::Io => {
                if !self.little.is_empty() {
                    Some(&self.little)
                } else {
                    None
                }
            }
        }
    }

    /// 供 rayon 全局线程池使用的并行度（不把小核算进来）。
    pub fn compute_threads(&self) -> usize {
        let n = if self.big_non_prime.len() >= 2 {
            self.big_non_prime.len()
        } else {
            self.big.len()
        };
        n.max(1).min(8)
    }

    /// 供导出管线使用的并行转换 worker 数：至少 1，最多占大核（非 prime）的一半多一点，
    /// 给 GL 主线程和 rayon 噪域栅格化留出余量。
    pub fn convert_workers(&self) -> usize {
        let pool = if self.big_non_prime.len() >= 2 {
            self.big_non_prime.len()
        } else {
            self.big.len()
        };
        (pool / 2).max(1).min(4)
    }

    pub fn summary(&self) -> String {
        format!(
            "prime={:?} big={:?} little={:?} max_freq={} min_freq={} rayon={} convert={}",
            self.prime,
            self.big,
            self.little,
            self.max_freq,
            self.min_freq,
            self.compute_threads(),
            self.convert_workers()
        )
    }
}

/// 纯解析：输入是若干行 `cpuN <scaling_max_freq>`，输出集群划分。
/// 频率相同（或相差 <15%）的核心归入同一集群；按频率降序排，最高的为 prime，
/// 频率 >= 全局最高 85% 的为大核，其余为小核。
///
/// 没有频率信息（全部为 0，例如桌面 / 某些容器）时退化为「所有核心都是大核、不设 prime、
/// 不设小核」，即完全不绑核。
pub fn parse_cpu_freqs(lines: &str) -> Topology {
    let mut freqs: BTreeMap<usize, u64> = BTreeMap::new();
    for line in lines.lines() {
        let mut parts = line.split_whitespace();
        let (Some(cpu), Some(freq)) = (parts.next(), parts.next()) else { continue };
        let Some(id) = cpu.strip_prefix("cpu").and_then(|s| s.parse::<usize>().ok()) else { continue };
        let Ok(f) = freq.parse::<u64>() else { continue };
        freqs.insert(id, f);
    }
    if freqs.is_empty() {
        return Topology::default();
    }
    let all: Vec<usize> = freqs.keys().copied().collect();
    let max_freq = *freqs.values().max().unwrap_or(&0);
    let min_freq = *freqs.values().filter(|&&f| f > 0).min().unwrap_or(&0);
    if max_freq == 0 {
        return Topology { all, ..Default::default() };
    }

    // 按最高频率降序聚簇；同一 policy（同频）的核心归为一组。
    let mut by_freq: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (&cpu, &freq) in &freqs {
        by_freq.entry(freq).or_default().push(cpu);
    }
    let clusters: Vec<(u64, Vec<usize>)> = by_freq.into_iter().rev().collect();
    let big_threshold = max_freq * 85 / 100;
    let mut big = Vec::new();
    let mut little = Vec::new();
    for (freq, cpus) in &clusters {
        if *freq >= big_threshold {
            big.extend(cpus.iter().copied());
        } else {
            little.extend(cpus.iter().copied());
        }
    }
    big.sort_unstable();
    little.sort_unstable();
    // 只有存在多个频率档位时才有「超大核 / prime」概念；全机同频时不单独划 prime。
    let prime = if clusters.len() > 1 {
        clusters.first().map(|(_, cpus)| cpus.clone()).unwrap_or_default()
    } else {
        Vec::new()
    };
    let big_non_prime: Vec<usize> = big.iter().copied().filter(|c| !prime.contains(c)).collect();

    Topology { all, prime, big, big_non_prime, little, max_freq, min_freq }
}

/// 在线核心列表，形如 `0-3,5,7`。
pub fn parse_online(raw: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for part in raw.trim().split(',') {
        if let Some((a, b)) = part.split_once('-') {
            if let (Ok(a), Ok(b)) = (a.parse::<usize>(), b.parse::<usize>()) {
                out.extend(a..=b);
            }
        } else if let Ok(a) = part.parse::<usize>() {
            out.push(a);
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn read_sysfs_topology() -> Topology {
    let root = "/sys/devices/system/cpu";
    let mut lines = String::new();
    let online = std::fs::read_to_string(format!("{root}/online"))
        .map(|s| parse_online(&s))
        .unwrap_or_default();
    for entry in std::fs::read_dir(root).ok().into_iter().flatten().flatten() {
        let Ok(name) = entry.file_name().into_string() else { continue };
        if !name.starts_with("cpu") || !name[3..].chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let id: usize = name[3..].parse().unwrap_or(usize::MAX);
        if id == usize::MAX || (!online.is_empty() && !online.contains(&id)) {
            continue;
        }
        // `cpuinfo_max_freq` 是硬件静态上限，开机早期也比 `scaling_max_freq` 先就绪
        // （实测 kalama 上 policy0 的 scaling_max_freq 在引擎启动时还为空，会漏掉整个小核簇）。
        // 依次回退，保证任何启动时机都能拿到完整的大小核拓扑。
        let freq = [
            "cpufreq/cpuinfo_max_freq",
            "cpufreq/scaling_max_freq",
            "cpufreq/scaling_cur_freq",
        ]
        .iter()
        .find_map(|p| {
            let s = std::fs::read_to_string(format!("{root}/{name}/{p}")).ok()?;
            let f = s.trim().parse::<u64>().ok()?;
            (f > 0).then_some(f)
        });
        if let Some(freq) = freq {
            lines.push_str(&format!("{name} {freq}\n"));
        }
    }
    let mut topo = parse_cpu_freqs(&lines);
    if !online.is_empty() && topo.all.is_empty() {
        topo.all = online.clone();
        topo.big = online;
    }
    topo
}

pub static TOPOLOGY: Lazy<Topology> = Lazy::new(read_sysfs_topology);

/// 返回当前进程检测到的大小核拓扑。
pub fn topology() -> &'static Topology {
    &TOPOLOGY
}

#[cfg(any(target_os = "android", target_os = "linux"))]
fn set_affinity(cores: &[usize]) -> bool {
    if cores.is_empty() || cfg!(target_endian = "big") {
        return false;
    }
    let mut mask = [0u8; 128]; // bionic CPU_SETSIZE = 1024 bits = 128 bytes
    for &cpu in cores {
        if cpu >= 1024 {
            continue;
        }
        mask[cpu / 8] |= 1 << (cpu % 8);
    }
    // 用裸 syscall 而不依赖 libc::cpu_set_t：各 libc 的结构体大小不同，
    // 内核接受 128 字节的 cpumask 位图，Android 各版本都一致。
    let ret = unsafe { libc::syscall(libc::SYS_sched_setaffinity, 0, mask.len(), mask.as_ptr()) };
    ret == 0
}

#[cfg(not(any(target_os = "android", target_os = "linux")))]
fn set_affinity(_cores: &[usize]) -> bool {
    false
}

fn set_nice(nice: i32) {
    #[cfg(any(target_os = "android", target_os = "linux"))]
    unsafe {
        // 失败（RLIMIT_NICE / ROM 限制）不影响功能，只失去优先级加成。
        let _ = libc::setpriority(libc::PRIO_PROCESS, 0, nice);
    }
    #[cfg(not(any(target_os = "android", target_os = "linux")))]
    let _ = nice;
}

/// 把**当前线程**按角色绑到对应的核心组并设置 nice。
/// 返回是否成功设置了亲和性（false 表示系统限制或拓扑不可知，已安全降级）。
pub fn pin_current(role: Role) -> bool {
    let ok = match topology().cores_for(role) {
        Some(cores) => set_affinity(cores),
        None => false,
    };
    set_nice(role.nice());
    ok
}

/// 把当前线程钉在某一颗具体核心上（导出转换 worker 用），失败则退回大核组。
pub fn pin_core(core: usize) -> bool {
    if set_affinity(&[core]) {
        set_nice(Role::Compute.nice());
        true
    } else {
        pin_current(Role::Compute)
    }
}

/// 一次性初始化全局 rayon 线程池：线程数限定在大核、启动时绑到大核并提升优先级。
/// 必须在任何 `par_iter` 之前调用（rayon 的全局池只能建一次，重复调用会被安全忽略）。
pub fn init_global() {
    // 先让 TOPOLOGY 完成解析，顺便在 logcat 留一行拓扑摘要便于排错。
    let topo = topology();
    tracing::info!("cpu sched topology: {}", topo.summary());
    let threads = topo.compute_threads();
    let cores: Vec<usize> = topo.cores_for(Role::Compute).map(|c| c.to_vec()).unwrap_or_default();
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|i| format!("dpr-compute-{i}"))
        .start_handler(move |i| {
            if !cores.is_empty() {
                // 尽量让每个 rayon worker 落在不同的大核上，减少缓存抢占。
                let core = cores[i % cores.len()];
                let _ = set_affinity(&[core]);
            }
            set_nice(Role::Compute.nice());
        })
        .build_global();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_1_4_3_topology() {
        // 骁龙 8 Gen 2（kalama）：1 超大核 2.9568GHz + 4 大核 2.8032GHz + 3 小核
        let raw = "\
cpu0 672000
cpu1 1017600
cpu2 672000
cpu3 2803200
cpu4 2803200
cpu5 2803200
cpu6 2803200
cpu7 2956800
";
        let t = parse_cpu_freqs(raw);
        assert_eq!(t.all, vec![0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(t.prime, vec![7]);
        assert_eq!(t.big, vec![3, 4, 5, 6, 7]);
        assert_eq!(t.big_non_prime, vec![3, 4, 5, 6]);
        assert_eq!(t.little, vec![0, 1, 2]);
        assert_eq!(t.compute_threads(), 4);
        assert_eq!(t.convert_workers(), 2);
        assert_eq!(t.cores_for(Role::Render), Some(&[7][..]));
        assert_eq!(t.cores_for(Role::Io), Some(&[0, 1, 2][..]));
    }

    #[test]
    fn parse_4_4_topology() {
        let raw = "\
cpu0 1800000
cpu1 1800000
cpu2 1800000
cpu3 1800000
cpu4 2600000
cpu5 2600000
cpu6 2600000
cpu7 2600000
";
        let t = parse_cpu_freqs(raw);
        assert_eq!(t.prime, vec![4, 5, 6, 7]);
        assert_eq!(t.big_non_prime, Vec::<usize>::new());
        assert_eq!(t.little, vec![0, 1, 2, 3]);
        assert_eq!(t.compute_threads(), 4);
        assert_eq!(t.convert_workers(), 2);
    }

    #[test]
    fn parse_homogeneous_and_empty() {
        let t = parse_cpu_freqs("cpu0 2400000\ncpu1 2400000\n");
        assert_eq!(t.big, vec![0, 1]);
        assert!(t.little.is_empty());
        assert!(t.prime.is_empty());
        assert_eq!(t.cores_for(Role::Io), None);
        assert_eq!(t.compute_threads(), 2);

        let empty = parse_cpu_freqs("garbage\n");
        assert!(empty.all.is_empty());
        assert_eq!(empty.compute_threads(), 1);
    }

    #[test]
    fn parse_online_ranges() {
        assert_eq!(parse_online("0-3,5,7\n"), vec![0, 1, 2, 3, 5, 7]);
        assert_eq!(parse_online("2-4,2"), vec![2, 3, 4]);
    }
}
