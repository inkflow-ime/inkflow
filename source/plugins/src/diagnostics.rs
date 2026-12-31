//! Fixed codes and resource identifiers only. A live file lock distinguishes
//! running workers from metadata left by a killed process, without heartbeats.
use crate::catalog;
use inkflow_project_data::resources;
use serde_json::{Value as V, json};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
fn time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn read_state(path: &Path) -> Result<V, &'static str> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(json!({})),
        Ok(m) if m.is_file() && m.len() <= 65536 => {}
        Ok(_) => return Err("state_invalid"),
        Err(_) => return Err("state_read"),
    }
    let bytes = std::fs::read(path).map_err(|_| "state_read")?;
    serde_json::from_slice::<V>(&bytes)
        .ok()
        .filter(V::is_object)
        .ok_or("state_invalid")
}

fn instance_version(p: &V, slot: &str) -> String {
    catalog::version(&json!([p["id"], p["$logic"], slot, p["views"][slot]]))
}
fn view_slot(scope: &str) -> &'static str {
    if scope == "events" { "window" } else { "task" }
}
pub struct Report {
    slot: &'static str,
    file: PathBuf,
    _lease: File,
    status: V,
}
impl Report {
    pub fn begin(home: &Path, p: &V, scope: &str) -> Option<Self> {
        let dir = home.join("status").join(p["id"].as_str()?);
        fs::create_dir_all(&dir).ok()?;
        // Action admission already owns <scope>.lock. A private writer guard
        // also protects state during EOF cleanup if the input host dies.
        let suffix = if scope == "events" { "lock" } else { "writer" };
        let lease = File::create(dir.join(format!("{scope}.{suffix}"))).ok()?;
        lease.try_lock().ok()?;
        let file = dir.join(format!("{scope}.json"));
        let slot = view_slot(scope);
        let status =
            json!({"phase":"starting","version":instance_version(p,slot),"started":time()});
        let mut r = Self {
            slot,
            file,
            _lease: lease,
            status,
        };
        r.save();
        Some(r)
    }
    fn save(&mut self) {
        self.status["updated"] = time().into();
        if let Ok(mut f) = tempfile::NamedTempFile::new_in(self.file.parent().unwrap())
            && serde_json::to_writer(&mut f, &self.status).is_ok()
        {
            let _ = f.persist(&self.file);
        }
    }
    pub fn fail(&mut self, code: &str, subject: &str) {
        self.status["failedAt"] = self.status["phase"].clone();
        self.error(code, subject);
        self.phase("failed");
    }
    pub fn failed(&self) -> bool {
        self.status["phase"] == "failed"
    }
    pub fn device_failure(&mut self) {
        if self.status["phase"] != "failed" {
            self.error("device_unavailable", "microphone");
            self.phase("failed");
        }
    }
    pub fn memory(&mut self, bytes: usize) {
        self.status["scriptAllocatedBytes"] = bytes.into();
        self.save();
    }
    pub fn queue(&mut self, dropped: u64) {
        if dropped > 0 && self.status["dropped"] != dropped {
            self.status["dropped"] = json!(dropped);
            self.save()
        }
    }
    pub fn surfaces(&mut self, info: V) {
        if self.status["surfaces"] != info {
            self.status["surfaces"] = info;
            self.save()
        }
    }
    pub fn phase(&mut self, phase: &str) {
        if self.status["phase"] != phase {
            self.status["phase"] = phase.into();
            self.save()
        }
    }
    pub fn error(&mut self, code: &str, subject: &str) {
        if self.status["lastError"]["code"] == code
            && self.status["lastError"]["subject"] == subject
        {
            return;
        }
        let subject = if crate::project::valid_id(subject) {
            subject
        } else {
            "instance"
        };
        self.status["lastError"] = json!({"code":code,"subject":subject,"time":time()});
        self.save()
    }
    pub fn update(&mut self, p: &V) {
        self.status["version"] = instance_version(p, self.slot).into();
        self.save()
    }
    pub fn event(&mut self, event: &V) {
        let kind = event["type"].as_str().unwrap_or_default();
        if matches!(
            kind,
            "native.failed"
                | "job.failed"
                | "socket.failed"
                | "window.failed"
                | "channel.failed"
                | "action.failed"
        ) {
            self.error(
                event["reason"].as_str().unwrap_or("view_failed"),
                event["name"].as_str().unwrap_or("window"),
            );
        }
        if matches!(
            kind,
            "native.ready"
                | "native.called"
                | "native.failed"
                | "socket.open"
                | "socket.closed"
                | "socket.failed"
                | "window.loaded"
                | "window.failed"
                | "window.closed"
        ) {
            let slot = kind.split_once('.').unwrap().0;
            self.status[slot] = json!(kind);
            if kind == "window.loaded" {
                self.status["viewLoads"] =
                    json!(self.status["viewLoads"].as_u64().unwrap_or_default() + 1);
            }
            self.save()
        }
    }
}
impl Drop for Report {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.fail("worker_panic", "instance");
        } else if self.status["phase"] == "starting" {
            self.fail("startup_failed", "entry");
        }
        if self.status["phase"] != "failed" {
            self.phase("stopped")
        }
    }
}
pub fn inspect(home: &Path, p: &V, connections: &V, deep: bool) -> V {
    let mut workers = json!({});
    let id = p["id"].as_str().unwrap();
    let root = home.join("status").join(id);
    for scope in std::iter::once("events".to_owned()).chain(
        p["actions"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| format!("action-{k}")),
    ) {
        if scope.contains(['/', '\\']) {
            continue;
        }
        let current = instance_version(p, view_slot(&scope));
        let state = home.join("state").join(inkflow_project_data::view::installation(p)).join(format!("{scope}.json"));
        if let Err(reason) = read_state(&state) {
            workers[scope] = json!({"version":current,"currentVersion":true,"running":false,
                "phase":"failed","lastError":{"code":reason,"subject":"state"}});
            continue;
        }
        let path = root.join(format!("{scope}.json"));
        let Ok(data) = fs::read(path) else { continue };
        let Ok(mut info) = serde_json::from_slice::<V>(&data) else {
            continue;
        };
        if !info.is_object() {
            continue;
        }
        let live = File::options()
            .read(true)
            .write(true)
            .open(root.join(format!("{scope}.lock")))
            .is_ok_and(|f| matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock)));
        info["running"] = (live
            && !matches!(
                info["phase"].as_str(),
                Some("failed" | "stopped" | "starting")
            ))
        .into();
        info["currentVersion"] = (info["version"] == current).into();
        if !live && !matches!(info["phase"].as_str(), Some("failed" | "stopped")) {
            info["phase"] = "disconnected".into();
        }
        workers[scope] = info;
    }
    let mut files = json!({});
    for (name, r) in p["resources"].as_object().into_iter().flatten() {
        let result = if deep {
            resources::verify(home, r)
        } else {
            resources::locate(home, r)
        };
        files[name] = json!({"sha256":r["sha256"],"error":result.as_ref().err(),"verified":deep&&result.is_ok()});
    }
    let mut endpoints = json!({});
    for (field, kind) in [("services", "http"), ("sockets", "websocket")] {
        for (name, service) in p[field].as_object().into_iter().flatten() {
            let c = &connections["plugins"][id][name];
            let configured = c["url"].is_string() && c["url"] == service["url"];
            endpoints[name] = json!({"type":kind,"configured":configured,"required":service["requiresConnection"]==true,
                "error":if !configured && service["requiresConnection"]==true{Some("connection_missing")}else{None}});
        }
    }
    json!({"native":crate::native::describe(p),"instances":workers,"resources":files,"connections":endpoints})
}

pub fn guidance() -> V {
    let mut codes = json!({
        "peer_unavailable":"检查对方是否处于当前应用的启用范围，且已有运行实例。",
        "action_unavailable":"检查 channels.commands 或目标动作的 callable 声明。",
        "action_busy":"等待同一动作结束后再调用。",
        "action_failed":"检查被调用动作的实例诊断，确认设备与任务可用。",
        "undeclared_channel":"先在 channels 中声明事件或共享状态。",
        "duplicate_call":"同一实例的未完成调用不能复用 id。",
        "invalid_call":"检查调用 id、请求编号及动作类型。",
        "revision_conflict":"重读插件目录 revision，再提交修改。",
        "binding_conflict":"调整冲突键位，或将项目绑定到互斥的应用。",
        "dependency_missing":"先安装声明的提供方。",
        "dependency_version":"核对提供方导出契约，重读 logicVersion 后更新导入。",
        "dependency_disabled":"在相同应用启用提供方，或先停用使用方。",
        "missing_capability":"检查当前平台的 project sdk 功能清单。可选功能可改为 optional。",
        "device_busy":"结束占用麦克风的任务后再触发。",
        "device_unavailable":"检查音频设备进程和麦克风是否可用。",
        "startup_failed":"核对入口模块、导入路径和默认导出。",
        "connection_lost":"核对网络状态和服务端关闭原因，重新发起任务。",
        "connect_timeout":"检查服务能否连接，必要时调整握手时限。",
        "send_timeout":"服务端接收超时，检查服务处理速度和网络。",
        "timeout":"异步任务超时，缩短请求或使用持久连接。",
        "transport":"检查网络和 HTTP 服务地址。",
        "server_failed":"服务端返回错误，请检查服务状态。",
        "rate_limited":"服务限流，请降低请求频率。",
        "script":"检查任务脚本和响应解析。",
        "capture_failed":"检查输入设备、采样设置及本地模型文件。",
        "resource_missing":"按来源获取文件，重新 stage 并核对摘要。",
        "resource_integrity":"用可信原件重新 stage，核对 SHA-256。",
        "resource_size":"检查文件长度并用原件恢复。",
        "view_failed":"检查窗口声明、视图模块与图形环境。",
        "script_failed":"检查同步入口的事件分支、返回对象和执行预算。",
        "connection_missing":"核对本机连接文件中的项目 ID、服务 ID 和地址。",
        "handshake_failed":"核对 WebSocket 服务地址、TLS 与鉴权配置。",
        "authorization_failed":"检查服务授权和本地连接头。",
        "backpressure":"减少发送频率或增大音频分块间隔。",
        "target_unavailable":"当前输入框缺少动作要求的显示或编辑能力，请检查触发时的 target 条件。",
        "stale_target":"项目或焦点已更换，已丢弃旧结果。",
        "outcome_unknown":"发送结果未知，先核对服务端，避免重复请求。",
        "disconnected":"工作进程未正常结束，检查运行环境后重新启用。"
    });
    codes.as_object_mut().unwrap().extend(
        json!({
            "bundle_missing":"缺少随包原生程序，请检查安装目录中的 workers。",
            "worker_platform":"项目未提供当前平台的原生程序。",
            "input_required":"此命令需要参数，不能直接通过按钮或快捷键执行。",
            "command_rejected":"插件拒绝了这次操作。",
            "state_invalid":"存档格式损坏，原件已保留。修复后重新启用。",
            "state_read":"无法读取存档，检查文件权限后重新启用。",
            "state_write":"未能保存状态，检查磁盘空间和写入权限。",
            "worker_panic":"工作线程异常结束，检查插件及原生执行日志。",
            "event_failed":"检查事件处理返回的动作与资源声明。",
            "worker_failed":"插件已退出，修正项目后重新启用。",
            "instance_unavailable":"检查实例锁或状态目录，确认是否已有同作用域实例。"
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    codes
}
// Publish only the effective switches. Never persist the focused application.
pub struct Coverage {
    _lease: File,
    path: PathBuf,
    previous: V,
}
impl Coverage {
    pub fn open(home: &Path) -> Option<Self> {
        let root = home.join("status");
        fs::create_dir_all(&root).ok()?;
        let f = File::create(root.join("scope.lock")).ok()?;
        f.try_lock().ok()?;
        Some(Self {
            _lease: f,
            path: root.join("scope.json"),
            previous: V::Null,
        })
    }
    pub fn publish(&mut self, b: &V, app: &str, lost: u64, failures: &V) {
        let mut v = json!({"$upstream":lost,"$failures":failures});
        for (id, _) in b["items"].as_object().into_iter().flatten() {
            v[id] = crate::project::enabled(b, id, app).into();
        }
        if self.previous == v {
            return;
        }
        if let Ok(mut f) = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())
            && serde_json::to_writer(&mut f, &v).is_ok()
            && f.persist(&self.path).is_ok()
        {
            self.previous = v;
        }
    }
}
pub fn coverage(home: &Path) -> V {
    let root = home.join("status");
    if let Ok(f) = File::options()
        .read(true)
        .write(true)
        .open(root.join("scope.lock"))
        && matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock))
    {
        return fs::read(root.join("scope.json"))
            .ok()
            .and_then(|v| serde_json::from_slice(&v).ok())
            .unwrap_or_default();
    }
    V::Null
}
