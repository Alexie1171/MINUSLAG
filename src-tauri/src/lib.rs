pub mod networking;
use networking::NetworkingState;
use std::process::Command;
use tauri::State;

// Learn more about Tauri commands at https://tauri.app/develop/calling-rust/
#[tauri::command]
fn greet(name: &str) -> String {
    format!("Hello, {}! You've been greeted from Rust!", name)
}

use std::net::IpAddr;
use std::time::Duration;
use std::sync::Arc;
use futures::future::join_all;


#[tauri::command]
async fn get_server_latency(host: String) -> Result<u64, String> {
    let addr: IpAddr = host.parse().map_err(|e| format!("Invalid IP address: {}", e))?;
    let client = Client::new(&Config::default()).map_err(|e| format!("Failed to create ping client: {}", e))?;
    networking::ping_once_async(&client, addr, 111, 0)
        .await
        .ok_or_else(|| "Ping timeout (ICMP & TCP:443)".to_string())
}

#[tauri::command]
async fn get_multiple_latencies(hosts: Vec<String>) -> Result<Vec<u64>, String> {
    let client = Arc::new(Client::new(&Config::default()).map_err(|e| format!("Ping client error: {}", e))?);
    let mut tasks = Vec::new();

    for (i, host) in hosts.into_iter().enumerate() {
        let client = client.clone();
        tasks.push(tokio::spawn(async move {
            if let Ok(addr) = host.parse::<IpAddr>() {
                if let Some(ms) = networking::ping_once_async(&client, addr, 200 + i as u16, 0).await {
                    return ms;
                }
            }
            0
        }));
    }

    let results = join_all(tasks).await;
    Ok(results.into_iter().map(|r| r.unwrap_or(0)).collect())
}
use surge_ping::{Client, Config, PingIdentifier, PingSequence};


#[tauri::command]
fn start_optimization<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<NetworkingState>,
) -> Result<String, String> {
    state.start(app).map(|_| "Optimization started".to_string())
}

#[tauri::command]
fn stop_optimization(state: State<NetworkingState>) {
    state.stop();
}

use networking::GameConfig;

// Debug Logger
fn log_debug(msg: &str) {
    use std::fs::OpenOptions;
    use std::io::Write;
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
    let dir = std::path::Path::new(&base).join("MinusLag");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("debug_log.txt");
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "[{:?}] {}", std::time::SystemTime::now(), msg);
    }
}

#[tauri::command]
fn set_active_game<R: tauri::Runtime>(config: GameConfig, state: State<NetworkingState>, app: tauri::AppHandle<R>) -> Result<(), String> {
    // Check if it's the same game to avoid redundant restarts
    if let Ok(active) = state.active_game.read() {
        if let Some(current) = active.as_ref() {
            if current.id == config.id && current.test_ip == config.test_ip {
                 // Already active, just update server IPs if needed
                 if let Ok(mut ips) = state.game_server_ips.write() {
                    *ips = config.server_ips.clone();
                 }
                 return Ok(());
            }
        }
    }

    log_debug(&format!("Command: set_active_game. Game: {}", config.name));
    
    // Also update game server IPs for route quality measurement
    if let Ok(mut ips) = state.game_server_ips.write() {
        *ips = config.server_ips.clone();
    }
    
    let was_running = state.is_running.load(std::sync::atomic::Ordering::SeqCst);
    
    // Stop if running to release WinDivert handle and filter
    if was_running {
        state.stop();
        // Short wait to ensure threads spin down
        std::thread::sleep(std::time::Duration::from_millis(150));
    }

    if let Ok(mut active_game) = state.active_game.write() {
        *active_game = Some(config);
    } else {
        return Err("Failed to acquire write lock for active game".into());
    }

    // Restart if it was running, now with new filter
    if was_running {
         state.start(app).map_err(|e| e.to_string())?;
         log_debug("Optimization Restarted for new game config.");
    }
    
    Ok(())
}


/// Set how many times each UDP game packet is duplicated.
/// 1 = no duplication (passthrough), 2 = send twice, 3 = send three times.
/// Higher values reduce packet loss at the cost of slightly more bandwidth.
#[tauri::command]
fn set_multipath_count(count: usize, state: State<NetworkingState>) {
    let clamped = count.clamp(1, 3);
    state.multipath_count.store(clamped, std::sync::atomic::Ordering::SeqCst);
}

/// Update the game server IPs used for route quality measurement.
/// Called automatically by set_active_game, but can also be called manually.
#[tauri::command]
fn set_game_servers(ips: Vec<String>, state: State<NetworkingState>) -> Result<(), String> {
    if let Ok(mut server_ips) = state.game_server_ips.write() {
        *server_ips = ips;
        Ok(())
    } else {
        Err("Failed to acquire write lock for game server IPs".into())
    }
}


#[tauri::command]
fn create_uac_bypass() -> Result<String, String> {
    use std::process::Command;
    use std::env;

    let exe_path = env::current_exe().map_err(|e| e.to_string())?;
    let exe_str = exe_path.to_str().ok_or("Invalid path")?;
    let user = env::var("USERNAME").unwrap_or_else(|_| "SYSTEM".to_string());

    // PowerShell script to create UAC bypass
    let ps_script = format!(
        r#"
$ErrorActionPreference = 'Stop'
$exePath = "{}"
$taskName = "StartMinusLag"

# 1. Registry RunAsAdmin
$regPath = "HKCU:\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers"
if (-not (Test-Path $regPath)) {{ New-Item -Path $regPath -Force | Out-Null }}
Set-ItemProperty -Path $regPath -Name $exePath -Value "~ RUNASADMIN"

# 2. Scheduled Task
Unregister-ScheduledTask -TaskName $taskName -Confirm:$false -ErrorAction SilentlyContinue
$action = New-ScheduledTaskAction -Execute $exePath
$principal = New-ScheduledTaskPrincipal -UserId "{}" -LogonType Interactive -RunLevel Highest
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit 0
Register-ScheduledTask -TaskName $taskName -Action $action -Principal $principal -Settings $settings | Out-Null

# 3. Shortcut
$WshShell = New-Object -comObject WScript.Shell
$shortcutPath = "$env:USERPROFILE\Desktop\Launch MINUS LAG.lnk"
$Shortcut = $WshShell.CreateShortcut($shortcutPath)
$Shortcut.TargetPath = "schtasks.exe"
$Shortcut.Arguments = "/run /tn `"$taskName`""
$Shortcut.IconLocation = "$exePath,0"
$Shortcut.Save()
"#,
        exe_str, user
    );

    let temp_dir = env::temp_dir();
    let script_path = temp_dir.join("minus_lag_bypass.ps1");
    std::fs::write(&script_path, ps_script).map_err(|e| e.to_string())?;

    // Run as standard user (the app is already Admin, so this inherits Admin)
    let output = Command::new("powershell")
        .args(&["-ExecutionPolicy", "Bypass", "-File", script_path.to_str().unwrap()])
        .output()
        .map_err(|e| e.to_string())?;

    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).to_string());
    }

    Ok("UAC Bypass configured! Check your Desktop for the new shortcut.".into())
}

#[tauri::command]
async fn optimize_system(_services_to_stop: Vec<String>, _state: State<'_, NetworkingState>) -> Result<String, String> {
    use std::os::windows::process::CommandExt;

    // Set Timer Resolution to 0.5ms (5000 units of 100-ns)
    unsafe {
        let ntdll = windows_sys::Win32::System::LibraryLoader::GetModuleHandleA("ntdll.dll\0".as_ptr());
        if ntdll != 0 {
            let func_name = "NtSetTimerResolution\0";
            let addr = windows_sys::Win32::System::LibraryLoader::GetProcAddress(ntdll, func_name.as_ptr());
            if let Some(func) = addr {
                let nt_set_timer_resolution: extern "system" fn(u32, i8, *mut u32) -> i32 = std::mem::transmute(func);
                let mut current_res = 0;
                nt_set_timer_resolution(5000, 1, &mut current_res);
            }
        }
    }

    let ps_script = r#"
$ErrorActionPreference = 'SilentlyContinue'
$stopped = 0
"#;

    let ps_script_part2 = r#"
$code = @"
using System;
using System.Runtime.InteropServices;

public class Ram {
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool SetSystemFileCacheSize(IntPtr MinimumFileCacheSize, IntPtr MaximumFileCacheSize, int Flags);

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool OpenProcessToken(IntPtr ProcessHandle, uint DesiredAccess, out IntPtr TokenHandle);

    [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Auto)]
    static extern bool LookupPrivilegeValue(string lpSystemName, string lpName, out LUID lpLuid);

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool AdjustTokenPrivileges(IntPtr TokenHandle, bool DisableAllPrivileges, ref TOKEN_PRIVILEGES NewState, uint BufferLength, IntPtr PreviousState, IntPtr ReturnLength);

    [DllImport("ntdll.dll")]
    static extern uint NtSetSystemInformation(int SystemInformationClass, IntPtr SystemInformation, int SystemInformationLength);

    [StructLayout(LayoutKind.Sequential)]
    struct LUID {
        public uint LowPart;
        public int HighPart;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct TOKEN_PRIVILEGES {
        public uint PrivilegeCount;
        public LUID Luid;
        public uint Attributes;
    }

    public static void Clear() {
        // 1. Clear Standby List Only (requires SeProfileSingleProcessPrivilege)
        try {
            IntPtr tokenHandle;
            if (OpenProcessToken(System.Diagnostics.Process.GetCurrentProcess().Handle, 0x0020 | 0x0008, out tokenHandle)) {
                LUID luid;
                if (LookupPrivilegeValue(null, "SeProfileSingleProcessPrivilege", out luid)) {
                    TOKEN_PRIVILEGES tp = new TOKEN_PRIVILEGES();
                    tp.PrivilegeCount = 1;
                    tp.Luid = luid;
                    tp.Attributes = 2; // SE_PRIVILEGE_ENABLED
                    AdjustTokenPrivileges(tokenHandle, false, ref tp, 0, IntPtr.Zero, IntPtr.Zero);

                    IntPtr ptr = Marshal.AllocHGlobal(4);
                    // SystemMemoryListCommand: 4 = EmptyStandbyList
                    Marshal.WriteInt32(ptr, 4);
                    NtSetSystemInformation(80, ptr, 4);
                    Marshal.FreeHGlobal(ptr);
                }
            }
        } catch {}
    }
}
"@
Add-Type -TypeDefinition $code
    try {
        $before = (Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory
        [Ram]::Clear()
        $after = (Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory
        $cleared_kb = $after - $before
        if ($cleared_kb -lt 0) { $cleared_kb = 0 }
        $ram_cleared = [Math]::Round($cleared_kb / 1024 / 1024, 2)
    } catch { 
        $ram_cleared = 0 
    }

    $result = @{
        ram_cleared_gb = $ram_cleared
        timer_resolution = 0.5
    }
    $json = $result | ConvertTo-Json -Compress
    Write-Output $json
"#;
    let ps_script = format!("{}\n{}", ps_script, ps_script_part2);

    let output = tokio::task::spawn_blocking(move || {
        Command::new("powershell")
            .args(&["-NoProfile", "-WindowStyle", "Hidden", "-ExecutionPolicy", "Bypass", "-Command", &ps_script])
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .output()
    }).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;

    let out_str = String::from_utf8_lossy(&output.stdout).trim().to_string();
    
    let json_start = out_str.find('{');
    let json_end = out_str.rfind('}');
    
    if let (Some(start), Some(end)) = (json_start, json_end) {
        if start < end {
            return Ok(out_str[start..=end].to_string());
        }
    }
    
    Ok(r#"{"ram_cleared_gb":0,"timer_resolution":0.5}"#.to_string())
}

#[tauri::command]
async fn revert_system(state: State<'_, NetworkingState>) -> Result<String, String> {
    revert_system_internal(state.inner()).await
}

pub async fn revert_system_internal(_state: &NetworkingState) -> Result<String, String> {
    // Revert Timer Resolution
    // Revert Timer Resolution
    unsafe {
        let ntdll = windows_sys::Win32::System::LibraryLoader::GetModuleHandleA("ntdll.dll\0".as_ptr());
        if ntdll != 0 {
            let func_name = "NtSetTimerResolution\0";
            let addr = windows_sys::Win32::System::LibraryLoader::GetProcAddress(ntdll, func_name.as_ptr());
            if let Some(func) = addr {
                let nt_set_timer_resolution: extern "system" fn(u32, i8, *mut u32) -> i32 = std::mem::transmute(func);
                let mut current_res = 0;
                // SetResolution = 0 means revert to default
                nt_set_timer_resolution(5000, 0, &mut current_res);
            }
        }
    }

    Ok("Reverted latency settings".to_string())
}

pub fn spawn_detached_revert(_state: &NetworkingState) -> Result<(), String> {
    // Revert Timer Resolution (sync is fine here, it's instant)
    // Revert Timer Resolution (sync is fine here, it's instant)
    unsafe {
        let ntdll = windows_sys::Win32::System::LibraryLoader::GetModuleHandleA("ntdll.dll\0".as_ptr());
        if ntdll != 0 {
            let func_name = "NtSetTimerResolution\0";
            let addr = windows_sys::Win32::System::LibraryLoader::GetProcAddress(ntdll, func_name.as_ptr());
            if let Some(func) = addr {
                let nt_set_timer_resolution: extern "system" fn(u32, i8, *mut u32) -> i32 = std::mem::transmute(func);
                let mut current_res = 0;
                nt_set_timer_resolution(5000, 0, &mut current_res);
            }
        }
    }
    Ok(())
}

#[derive(serde::Serialize, serde::Deserialize)]
struct RegistryBackup {
    network_throttling_index: Option<u32>,
    system_responsiveness: Option<u32>,
}

fn backup_file_path() -> std::path::PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
    std::path::Path::new(&base).join("MinusLag").join("backup.json")
}

#[tauri::command]
fn apply_registry_optimizations() -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    use winreg::enums::*;
    use winreg::RegKey;

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mm_path = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile";

    // Backup original values once before modifying
    let backup_path = backup_file_path();
    if !backup_path.exists() {
        let mut nti = None;
        let mut sr = None;
        if let Ok(mm_read) = hklm.open_subkey_with_flags(mm_path, KEY_READ) {
            nti = mm_read.get_value::<u32, _>("NetworkThrottlingIndex").ok();
            sr = mm_read.get_value::<u32, _>("SystemResponsiveness").ok();
        }
        if let Some(parent) = backup_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&RegistryBackup {
            network_throttling_index: nti,
            system_responsiveness: sr,
        }) {
            let _ = std::fs::write(&backup_path, json);
        }
    }

    // 1. Disable Windows Multimedia Network Throttling & Reserve 0% for background
    if let Ok(key) = hklm.open_subkey_with_flags(mm_path, KEY_WRITE) {
        let _ = key.set_value("NetworkThrottlingIndex", &0xffffffffu32);
        let _ = key.set_value("SystemResponsiveness", &0u32);
    }

    // 2. TCP NoDelay & Ack Frequency (per interface)
    let interfaces_path = "System\\CurrentControlSet\\Services\\Tcpip\\Parameters\\Interfaces";
    if let Ok(interfaces_key) = hklm.open_subkey_with_flags(interfaces_path, KEY_READ) {
        for name in interfaces_key.enum_keys().filter_map(|res| res.ok()) {
            if let Ok(interface_key) = hklm.open_subkey_with_flags(format!("{}\\{}", interfaces_path, name), KEY_WRITE) {
                let _ = interface_key.set_value("TcpAckFrequency", &1u32);
                let _ = interface_key.set_value("TCPNoDelay", &1u32);
            }
        }
    }

    // 3. Windows Policy QoS DSCP 46 (Expedited Forwarding) for Valorant
    let qos_path = "SOFTWARE\\Policies\\Microsoft\\Windows\\QoS\\MinusLag_Valorant";
    if let Ok((qos_key, _)) = hklm.create_subkey(qos_path) {
        let _ = qos_key.set_value("Version", &"1.0");
        let _ = qos_key.set_value("Application Name", &"VALORANT-Win64-Shipping.exe");
        let _ = qos_key.set_value("Protocol", &"*");
        let _ = qos_key.set_value("Local Port", &"*");
        let _ = qos_key.set_value("Local IP", &"*");
        let _ = qos_key.set_value("Local IP Prefix Length", &"*");
        let _ = qos_key.set_value("Remote Port", &"*");
        let _ = qos_key.set_value("Remote IP", &"*");
        let _ = qos_key.set_value("Remote IP Prefix Length", &"*");
        let _ = qos_key.set_value("DSCP Value", &"46");
        let _ = qos_key.set_value("Throttle Rate", &"-1");
    }

    // 4. Fast Gaming DNS (Cloudflare 1.1.1.1 / 1.0.0.1 on active Up adapters)
    let _ = Command::new("powershell")
        .args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            "Get-NetAdapter | Where-Object { $_.Status -eq 'Up' -and $_.InterfaceDescription -notmatch 'Virtual|Loopback' } | Set-DnsClientServerAddress -ServerAddresses ('1.1.1.1','1.0.0.1')"
        ])
        .creation_flags(0x08000000)
        .output();

    // 5. Low-latency TCP stack tuning, High Performance power plan & DNS flush
    for (cmd, args) in [
        ("netsh", vec!["int", "tcp", "set", "global", "autotuninglevel=normal"]),
        ("netsh", vec!["int", "tcp", "set", "heuristics", "disabled"]),
        ("netsh", vec!["int", "tcp", "set", "global", "ecncapability=disabled"]),
        ("netsh", vec!["int", "tcp", "set", "global", "rss=enabled"]),
        ("powercfg", vec!["/setactive", "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c"]),
        ("ipconfig", vec!["/flushdns"]),
    ] {
        let _ = Command::new(cmd)
            .args(args)
            .creation_flags(0x08000000)
            .output();
    }

    Ok("Network registry, QoS DSCP 46, Cloudflare 1.1.1.1 DNS, TCP/IP, and High Performance power optimizations applied!".to_string())
}

#[tauri::command]
fn restore_registry_optimizations() -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    use winreg::enums::*;
    use winreg::RegKey;

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mm_path = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile";

    let backup_path = backup_file_path();
    let backup: Option<RegistryBackup> = std::fs::read_to_string(&backup_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());

    if let Ok(key) = hklm.open_subkey_with_flags(mm_path, KEY_WRITE) {
        let nti = backup.as_ref().and_then(|b| b.network_throttling_index).unwrap_or(10);
        let sr = backup.as_ref().and_then(|b| b.system_responsiveness).unwrap_or(20);
        let _ = key.set_value("NetworkThrottlingIndex", &nti);
        let _ = key.set_value("SystemResponsiveness", &sr);
    }

    let interfaces_path = "System\\CurrentControlSet\\Services\\Tcpip\\Parameters\\Interfaces";
    if let Ok(interfaces_key) = hklm.open_subkey_with_flags(interfaces_path, KEY_READ) {
        for name in interfaces_key.enum_keys().filter_map(|res| res.ok()) {
            if let Ok(interface_key) = hklm.open_subkey_with_flags(format!("{}\\{}", interfaces_path, name), KEY_WRITE) {
                let _ = interface_key.delete_value("TcpAckFrequency");
                let _ = interface_key.delete_value("TCPNoDelay");
            }
        }
    }

    if let Ok(qos_root) = hklm.open_subkey_with_flags("SOFTWARE\\Policies\\Microsoft\\Windows\\QoS", KEY_WRITE) {
        let _ = qos_root.delete_subkey_all("MinusLag_Valorant");
    }

    // Restore DHCP DNS on active adapters
    let _ = Command::new("powershell")
        .args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            "Get-NetAdapter | Where-Object { $_.Status -eq 'Up' -and $_.InterfaceDescription -notmatch 'Virtual|Loopback' } | Set-DnsClientServerAddress -ResetServerAddresses"
        ])
        .creation_flags(0x08000000)
        .output();

    // Restore Balanced Power Plan
    let _ = Command::new("powercfg")
        .args(["/setactive", "381b4222-f694-41f0-9685-ff5bb260df2e"])
        .creation_flags(0x08000000)
        .output();

    if backup_path.exists() {
        let _ = std::fs::remove_file(backup_path);
    }

    Ok("Restored Windows default network, QoS, DNS, and power settings.".to_string())
}

#[derive(serde::Serialize)]
struct OptimizationStatus {
    id: String,
    title: String,
    description: String,
    is_applied: bool,
    status_text: String,
}

#[tauri::command]
fn get_optimization_statuses() -> Vec<OptimizationStatus> {
    use std::os::windows::process::CommandExt;
    use winreg::enums::*;
    use winreg::RegKey;

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);

    // 1. Nagle check
    let mut nagle_applied = false;
    let interfaces_path = "System\\CurrentControlSet\\Services\\Tcpip\\Parameters\\Interfaces";
    if let Ok(interfaces_key) = hklm.open_subkey_with_flags(interfaces_path, KEY_READ) {
        for name in interfaces_key.enum_keys().filter_map(|r| r.ok()) {
            if let Ok(k) = hklm.open_subkey_with_flags(format!("{}\\{}", interfaces_path, name), KEY_READ) {
                let ack: u32 = k.get_value("TcpAckFrequency").unwrap_or(0);
                let nodelay: u32 = k.get_value("TCPNoDelay").unwrap_or(0);
                if ack == 1 && nodelay == 1 {
                    nagle_applied = true;
                    break;
                }
            }
        }
    }

    // 2. Network throttling check
    let mut throttling_applied = false;
    if let Ok(mm_key) = hklm.open_subkey_with_flags(
        "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile",
        KEY_READ,
    ) {
        let nti: u32 = mm_key.get_value("NetworkThrottlingIndex").unwrap_or(10);
        throttling_applied = nti == 0xffffffff;
    }

    // 3. Valorant QoS DSCP 46 check
    let mut qos_applied = false;
    if let Ok(qos_key) = hklm.open_subkey_with_flags(
        "SOFTWARE\\Policies\\Microsoft\\Windows\\QoS\\MinusLag_Valorant",
        KEY_READ,
    ) {
        let dscp: String = qos_key.get_value("DSCP Value").unwrap_or_default();
        qos_applied = dscp == "46";
    }

    // 4. Cloudflare 1.1.1.1 DNS check
    let mut dns_applied = false;
    if let Ok(out) = Command::new("powershell")
        .args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            "(Get-DnsClientServerAddress -AddressFamily IPv4 | Select-Object -ExpandProperty ServerAddresses) -contains '1.1.1.1'"
        ])
        .creation_flags(0x08000000)
        .output()
    {
        dns_applied = String::from_utf8_lossy(&out.stdout).trim().eq_ignore_ascii_case("True");
    }

    vec![
        OptimizationStatus {
            id: "nagle".into(),
            title: "Disable Nagle's Algorithm".into(),
            description: "Sets TcpAckFrequency=1 & TCPNoDelay=1 on network adapters.".into(),
            is_applied: nagle_applied,
            status_text: if nagle_applied { "Applied".into() } else { "Default".into() },
        },
        OptimizationStatus {
            id: "throttling".into(),
            title: "Disable Network Throttling".into(),
            description: "Prevents Windows multimedia scheduler from throttling packets.".into(),
            is_applied: throttling_applied,
            status_text: if throttling_applied { "Applied".into() } else { "Default".into() },
        },
        OptimizationStatus {
            id: "qos".into(),
            title: "Valorant QoS Priority (DSCP 46)".into(),
            description: "Tags VALORANT-Win64-Shipping.exe traffic with Expedited Forwarding.".into(),
            is_applied: qos_applied,
            status_text: if qos_applied { "Applied".into() } else { "Not Set".into() },
        },
        OptimizationStatus {
            id: "dns".into(),
            title: "Fast Gaming DNS (1.1.1.1)".into(),
            description: "Uses Cloudflare 1.1.1.1 / 1.0.0.1 for faster DNS resolution.".into(),
            is_applied: dns_applied,
            status_text: if dns_applied { "1.1.1.1 Active".into() } else { "ISP / Default".into() },
        },
        OptimizationStatus {
            id: "tcp".into(),
            title: "TCP/IP Low-Latency Tuning".into(),
            description: "Disables TCP heuristics & ECN; enables RSS.".into(),
            is_applied: false,
            status_text: "Ready".into(),
        },
        OptimizationStatus {
            id: "power".into(),
            title: "High Performance Power Plan".into(),
            description: "Prevents CPU/NIC downclocking that causes micro-spikes.".into(),
            is_applied: false,
            status_text: "Check / Apply".into(),
        },
    ]
}

#[tauri::command]
fn apply_single_optimization(id: String) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    use winreg::enums::*;
    use winreg::RegKey;

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    match id.as_str() {
        "nagle" => {
            let interfaces_path = "System\\CurrentControlSet\\Services\\Tcpip\\Parameters\\Interfaces";
            if let Ok(interfaces_key) = hklm.open_subkey_with_flags(interfaces_path, KEY_READ) {
                for name in interfaces_key.enum_keys().filter_map(|r| r.ok()) {
                    if let Ok(k) = hklm.open_subkey_with_flags(format!("{}\\{}", interfaces_path, name), KEY_WRITE) {
                        let _ = k.set_value("TcpAckFrequency", &1u32);
                        let _ = k.set_value("TCPNoDelay", &1u32);
                    }
                }
            }
            Ok("Disabled Nagle's Algorithm.".into())
        }
        "throttling" => {
            let mm_path = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile";
            if let Ok(key) = hklm.open_subkey_with_flags(mm_path, KEY_WRITE) {
                let _ = key.set_value("NetworkThrottlingIndex", &0xffffffffu32);
                let _ = key.set_value("SystemResponsiveness", &0u32);
            }
            Ok("Disabled Windows Multimedia Network Throttling.".into())
        }
        "qos" => {
            let qos_path = "SOFTWARE\\Policies\\Microsoft\\Windows\\QoS\\MinusLag_Valorant";
            if let Ok((qos_key, _)) = hklm.create_subkey(qos_path) {
                let _ = qos_key.set_value("Version", &"1.0");
                let _ = qos_key.set_value("Application Name", &"VALORANT-Win64-Shipping.exe");
                let _ = qos_key.set_value("Protocol", &"*");
                let _ = qos_key.set_value("Local Port", &"*");
                let _ = qos_key.set_value("Local IP", &"*");
                let _ = qos_key.set_value("Local IP Prefix Length", &"*");
                let _ = qos_key.set_value("Remote Port", &"*");
                let _ = qos_key.set_value("Remote IP", &"*");
                let _ = qos_key.set_value("Remote IP Prefix Length", &"*");
                let _ = qos_key.set_value("DSCP Value", &"46");
                let _ = qos_key.set_value("Throttle Rate", &"-1");
            }
            Ok("Enabled Valorant DSCP 46 QoS priority.".into())
        }
        "dns" => {
            let _ = Command::new("powershell")
                .args([
                    "-NoProfile", "-WindowStyle", "Hidden", "-Command",
                    "Get-NetAdapter | Where-Object { $_.Status -eq 'Up' -and $_.InterfaceDescription -notmatch 'Virtual|Loopback' } | Set-DnsClientServerAddress -ServerAddresses ('1.1.1.1','1.0.0.1')"
                ])
                .creation_flags(0x08000000)
                .output();
            let _ = Command::new("ipconfig").args(["/flushdns"]).creation_flags(0x08000000).output();
            Ok("Applied Cloudflare 1.1.1.1 / 1.0.0.1 DNS and flushed cache.".into())
        }
        "tcp" => {
            for args in [
                vec!["int", "tcp", "set", "global", "autotuninglevel=normal"],
                vec!["int", "tcp", "set", "heuristics", "disabled"],
                vec!["int", "tcp", "set", "global", "ecncapability=disabled"],
                vec!["int", "tcp", "set", "global", "rss=enabled"],
            ] {
                let _ = Command::new("netsh").args(args).creation_flags(0x08000000).output();
            }
            Ok("Applied TCP/IP low-latency tuning.".into())
        }
        "power" => {
            let _ = Command::new("powercfg")
                .args(["/setactive", "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c"])
                .creation_flags(0x08000000)
                .output();
            Ok("Switched to High Performance power plan.".into())
        }
        _ => Err("Unknown optimization ID".into()),
    }
}

#[derive(serde::Serialize)]
struct RegionRouteResult {
    name: String,
    city: String,
    host: String,
    avg_ms: f64,
    jitter_ms: f64,
    reachable: bool,
}

#[tauri::command]
async fn benchmark_valorant_regions() -> Result<Vec<RegionRouteResult>, String> {
    let regions = [
        ("AP - Mumbai", "Mumbai, IN", "dynamodb.ap-south-1.amazonaws.com"),
        ("AP - Singapore", "Singapore, SG", "dynamodb.ap-southeast-1.amazonaws.com"),
        ("AP - Tokyo", "Tokyo, JP", "dynamodb.ap-northeast-1.amazonaws.com"),
        ("AP - Hong Kong", "Hong Kong, HK", "dynamodb.ap-east-1.amazonaws.com"),
        ("AP - Sydney", "Sydney, AU", "dynamodb.ap-southeast-2.amazonaws.com"),
        ("EU - Frankfurt", "Frankfurt, DE", "dynamodb.eu-central-1.amazonaws.com"),
        ("EU - London", "London, UK", "dynamodb.eu-west-2.amazonaws.com"),
        ("EU - Paris", "Paris, FR", "dynamodb.eu-west-3.amazonaws.com"),
        ("EU - Stockholm", "Stockholm, SE", "dynamodb.eu-north-1.amazonaws.com"),
        ("ME - Bahrain", "Manama, BH", "dynamodb.me-south-1.amazonaws.com"),
        ("NA - US East", "Ashburn, US", "dynamodb.us-east-1.amazonaws.com"),
        ("NA - US West", "Oregon, US", "dynamodb.us-west-2.amazonaws.com"),
        ("BR - Sao Paulo", "Sao Paulo, BR", "dynamodb.sa-east-1.amazonaws.com"),
    ];

    let mut tasks = Vec::new();
    for (name, city, host) in regions {
        tasks.push(tokio::spawn(async move {
            let addr_target = format!("{}:443", host);
            let mut rtts = Vec::new();
            for _ in 0..3 {
                let start = std::time::Instant::now();
                if let Ok(Ok(_)) = tokio::time::timeout(
                    std::time::Duration::from_millis(1200),
                    tokio::net::TcpStream::connect(&addr_target),
                ).await {
                    rtts.push(start.elapsed().as_secs_f64() * 1000.0);
                }
                tokio::time::sleep(std::time::Duration::from_millis(40)).await;
            }
            if rtts.is_empty() {
                RegionRouteResult {
                    name: name.into(), city: city.into(), host: host.into(),
                    avg_ms: 9999.0, jitter_ms: 0.0, reachable: false,
                }
            } else {
                let avg = rtts.iter().sum::<f64>() / rtts.len() as f64;
                let jitter = if rtts.len() > 1 {
                    rtts.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>() / (rtts.len() - 1) as f64
                } else { 0.0 };
                RegionRouteResult {
                    name: name.into(),
                    city: city.into(),
                    host: host.into(),
                    avg_ms: (avg * 10.0).round() / 10.0,
                    jitter_ms: (jitter * 10.0).round() / 10.0,
                    reachable: true,
                }
            }
        }));
    }

    let mut results: Vec<RegionRouteResult> = join_all(tasks)
        .await
        .into_iter()
        .filter_map(|r| r.ok())
        .collect();

    results.sort_by(|a, b| {
        a.reachable.cmp(&b.reachable).reverse()
            .then_with(|| a.avg_ms.partial_cmp(&b.avg_ms).unwrap_or(std::cmp::Ordering::Equal))
    });
    Ok(results)
}

#[tauri::command]
async fn trace_mumbai_route(target_ip: Option<String>) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let target = target_ip
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "103.28.54.1".to_string());

    let output = tokio::task::spawn_blocking(move || {
        Command::new("tracert")
            .args(["-d", "-w", "700", "-h", "18", &target])
            .creation_flags(0x08000000)
            .output()
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;

    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    } else {
        Ok(text)
    }
}

#[derive(serde::Serialize)]
struct TunnelStatus {
    warp_installed: bool,
    warp_connected: bool,
    warp_status_text: String,
    wireguard_active: bool,
}

fn find_warp_cli() -> Option<String> {
    let default_path = r"C:\Program Files\Cloudflare\Cloudflare WARP\warp-cli.exe";
    if std::path::Path::new(default_path).exists() {
        return Some(default_path.to_string());
    }
    None
}

#[tauri::command]
fn get_tunnel_status() -> TunnelStatus {
    use std::os::windows::process::CommandExt;

    let mut warp_installed = false;
    let mut warp_connected = false;
    let mut warp_status_text = "Not Installed".to_string();

    if let Some(cli) = find_warp_cli() {
        warp_installed = true;
        if let Ok(out) = Command::new(&cli)
            .args(["status"])
            .creation_flags(0x08000000)
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
            warp_connected = text.to_lowercase().contains("connected") && !text.to_lowercase().contains("disconnected");
            warp_status_text = if warp_connected {
                "Connected (WARP)".to_string()
            } else {
                "Disconnected".to_string()
            };
        }
    }

    let mut wireguard_active = false;
    if let Ok(out) = Command::new("powershell")
        .args([
            "-NoProfile", "-WindowStyle", "Hidden", "-Command",
            "(Get-NetAdapter | Where-Object { $_.Status -eq 'Up' -and ($_.InterfaceDescription -match 'WireGuard|CloudflareWARP') }).Count -gt 0"
        ])
        .creation_flags(0x08000000)
        .output()
    {
        wireguard_active = String::from_utf8_lossy(&out.stdout).trim().eq_ignore_ascii_case("True");
    }

    TunnelStatus {
        warp_installed,
        warp_connected,
        warp_status_text,
        wireguard_active,
    }
}

#[tauri::command]
fn toggle_warp_tunnel(connect: bool) -> Result<String, String> {
    use std::os::windows::process::CommandExt;

    let cli = find_warp_cli().ok_or_else(|| {
        "Cloudflare WARP is not installed. Click 'Get Cloudflare WARP' to install it from https://1.1.1.1/.".to_string()
    })?;

    let arg = if connect { "connect" } else { "disconnect" };
    let out = Command::new(&cli)
        .args([arg])
        .creation_flags(0x08000000)
        .output()
        .map_err(|e| e.to_string())?;

    if out.status.success() {
        Ok(if connect {
            "Cloudflare WARP connected — routing via nearest Cloudflare PoP.".to_string()
        } else {
            "Cloudflare WARP disconnected.".to_string()
        })
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn run_lib<R: tauri::Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder
        .manage(NetworkingState::new())
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            use tauri::Manager;
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_positioner::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--minimized"])))
        .invoke_handler(tauri::generate_handler![
            greet,
            start_optimization,
            stop_optimization,
            get_server_latency,
            get_multiple_latencies,
            set_active_game,
            set_multipath_count,
            set_game_servers,
            create_uac_bypass,
            optimize_system,
            revert_system,
            apply_registry_optimizations,
            restore_registry_optimizations,
            get_optimization_statuses,
            apply_single_optimization,
            benchmark_valorant_regions,
            trace_mumbai_route,
            get_tunnel_status,
            toggle_warp_tunnel,
            networking::get_network_diagnostics,
            networking::run_game_executable,
        ])
}
