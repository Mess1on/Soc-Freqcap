// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use super::Role;
pub(super) fn role(name: &str, game: bool, nice: i64, policy: u64) -> Option<Role> {
    if nice < 0 || (policy != 0 && policy != 3) {
        return None;
    }
    if game {
        // 只识别提交辅助线程，不接管主渲染、音频或游戏逻辑线程。
        if matches!(
            name,
            "UnityGfxRenderS" | "RHIThread" | "GfxDeviceWorker" | "VulkanSubmit"
        ) {
            return Some(Role::Render);
        }
        if name == "Job.Worker"
            || name == "Job.worker"
            || numbered(name, "Job.Worker")
            || numbered(name, "Job.worker")
            || name == "TaskGraphNP"
            || numbered(name, "TaskGraphNP")
        {
            return Some(Role::Work);
        }
        return None;
    }
    const MAINT: [&str; 8] = [
        "Profile Saver",
        "Jit thread pool",
        "FinalizerDaemon",
        "HeapTaskDaemon",
        "ReferenceQueueD",
        "CleanupReferenc",
        "FileObserver",
        "PerfettoHprof",
    ];
    const IO: [&str; 11] = [
        "queued-work-loo",
        "SharedPreferenc",
        "OkHttp DiskLruC",
        "DiskLruCache",
        "glide-disk-cach",
        "Chrome_FileThre",
        "Chrome_CacheThr",
        "CookieMonster",
        "RoomDatabase",
        "AsyncDiskWrite",
        "SQLiteLog",
    ];
    if MAINT.contains(&name) {
        return Some(Role::Maint);
    }
    if IO.contains(&name)
        || numbered(name, "arch_disk_io_")
        || numbered(name, "WM.task-")
        || numbered(name, "disk-cache-")
        || numbered(name, "Room-IO-")
    {
        return Some(Role::Io);
    }
    None
}
fn numbered(name: &str, stem: &str) -> bool {
    let Some(rest) = name.strip_prefix(stem) else {
        return false;
    };
    let rest = rest.trim_start();
    !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
}
