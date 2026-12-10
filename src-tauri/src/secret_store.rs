//! 系统钥匙串的最小封装：按 `service` + `account` 读、写、删一条秘密。
//!
//! - macOS：经 `/usr/bin/security` 读写登录钥匙串。条目由它创建，访问控制里信任的也是它，
//!   以后读取不会弹授权框（同 `agy_account::keychain`）。
//! - Windows：凭据管理器里的普通凭据，目标名 `<service>:<account>`，用户名为 account。
//! - 其他平台没有处处可用的钥匙串，调用方需自行降级（例如写入仅本人可读的文件）。
//!
//! 调用方负责校验 account 与秘密的字符集：macOS 会把它们放进 `security -i` 的引号里。

#[cfg(target_os = "macos")]
pub(crate) use macos::{delete, read, write};
#[cfg(windows)]
pub(crate) use wincred::{delete, read, write};

/// macOS：经 `/usr/bin/security` 读写；秘密经标准输入传入，不出现在进程参数里。
#[cfg(target_os = "macos")]
// 不使用 security-framework 等原生绑定：条目由 /usr/bin/security 创建，后续读取不会弹授权框。
mod macos {
    use std::io::Write;
    use std::process::{Command, Stdio};

    use anyhow::{anyhow, Result};

    // 使用绝对路径，避免 PATH 中同名程序被调用。
    const SECURITY: &str = "/usr/bin/security";
    /// 找不到条目时的退出码（errSecItemNotFound）
    const NOT_FOUND_EXIT: i32 = 44;

    // 找不到条目返回 None；其他失败（钥匙串锁定、拒绝访问）返回错误。
    pub fn read(service: &str, account: &str) -> Result<Option<String>> {
        let output = Command::new(SECURITY)
            .args(["find-generic-password", "-s", service, "-a", account, "-w"])
            .stdin(Stdio::null())
            .output()?;
        if output.status.code() == Some(NOT_FOUND_EXIT) {
            return Ok(None);
        }
        if !output.status.success() {
            return Err(anyhow!("security 退出码 {:?}", output.status.code()));
        }
        let value = String::from_utf8(output.stdout)?;
        let value = value.trim_end_matches(['\r', '\n']);
        Ok((!value.is_empty()).then(|| value.to_string()))
    }

    /// `-U` 原地更新。令牌经 `security -i` 的标准输入传，不出现在进程参数里。
    // 写入同一 service + account 时原地更新，不会产生重复条目。
    pub fn write(service: &str, account: &str, value: &str) -> Result<()> {
        let line =
            format!("add-generic-password -U -s \"{service}\" -a \"{account}\" -w \"{value}\"\n");
        let mut child = Command::new(SECURITY)
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(line.as_bytes())?;
        }
        let output = child.wait_with_output()?;
        // `security -i` 出错也可能退出 0，错误只写在 stderr
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() || !stderr.trim().is_empty() {
            return Err(anyhow!(
                "security 退出码 {:?}: {}",
                output.status.code(),
                stderr.trim()
            ));
        }
        Ok(())
    }

    // 条目不存在也算删除成功，调用方可以重复调用。
    pub fn delete(service: &str, account: &str) -> Result<()> {
        let output = Command::new(SECURITY)
            .args(["delete-generic-password", "-s", service, "-a", account])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .output()?;
        if output.status.success() || output.status.code() == Some(NOT_FOUND_EXIT) {
            Ok(())
        } else {
            Err(anyhow!("security 退出码 {:?}", output.status.code()))
        }
    }
}

/// Windows 凭据管理器：普通凭据，目标名 `<service>:<account>`，用户名是 account。
#[cfg(windows)]
mod wincred {
    use std::ptr;

    use anyhow::{anyhow, Result};
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
    use windows_sys::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
        CRED_TYPE_GENERIC,
    };

    // Win32 宽字符接口要求以 0 结尾的 UTF-16 字符串。
    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 凭据目标名：`<service>:<account>`，不同用途的秘密互不覆盖。
    // 目标名同时是凭据管理器里显示的名称。
    fn target(service: &str, account: &str) -> String {
        format!("{service}:{account}")
    }

    pub fn read(service: &str, account: &str) -> Result<Option<String>> {
        let target = wide(&target(service, account));
        let mut credential: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: target 以 0 结尾、在调用期间存活；成功时 credential 指向系统分配的结构，下面用完即 CredFree。
        let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) };
        if ok == 0 {
            // SAFETY: 紧跟在失败的系统调用之后取错误码。
            let code = unsafe { GetLastError() };
            if code == ERROR_NOT_FOUND {
                return Ok(None);
            }
            return Err(anyhow!("CredReadW 失败（Windows 错误码 {code}）"));
        }
        // SAFETY: CredReadW 成功，credential 非空；blob 长度由系统给出，复制出来后再释放。
        let bytes = unsafe {
            let blob = &*credential;
            let bytes = if blob.CredentialBlob.is_null() || blob.CredentialBlobSize == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(blob.CredentialBlob, blob.CredentialBlobSize as usize)
                    .to_vec()
            };
            CredFree(credential as *const core::ffi::c_void);
            bytes
        };
        let value = String::from_utf8(bytes)?;
        Ok((!value.is_empty()).then_some(value))
    }

    pub fn write(service: &str, account: &str, value: &str) -> Result<()> {
        let blob = value.as_bytes();
        let mut target = wide(&target(service, account));
        let mut user = wide(account);
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_ptr() as *mut u8,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: user.as_mut_ptr(),
            ..Default::default()
        };
        // SAFETY: 结构里的指针都指向本函数里存活的缓冲区；CredWriteW 只读不写它们。
        let ok = unsafe { CredWriteW(&credential, 0) };
        if ok == 0 {
            // SAFETY: 紧跟在失败的系统调用之后取错误码。
            let code = unsafe { GetLastError() };
            return Err(anyhow!("CredWriteW 失败（Windows 错误码 {code}）"));
        }
        Ok(())
    }

    pub fn delete(service: &str, account: &str) -> Result<()> {
        let target = wide(&target(service, account));
        // SAFETY: target 以 0 结尾、在调用期间存活。
        let ok = unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
        if ok == 0 {
            // SAFETY: 紧跟在失败的系统调用之后取错误码。
            let code = unsafe { GetLastError() };
            if code != ERROR_NOT_FOUND {
                return Err(anyhow!("CredDeleteW 失败（Windows 错误码 {code}）"));
            }
        }
        Ok(())
    }
}
