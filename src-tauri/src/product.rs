//! Compile-time product boundary. Office never inherits original profile overrides.
use std::path::PathBuf;
pub const OFFICE: bool = cfg!(feature = "office");
pub const IDENTIFIER: &str = if OFFICE { "com.xmission.office.dev" } else { "com.xmission.app" };
pub const NAME: &str = if OFFICE { "灵域" } else { "Xmission" };
pub const CREDENTIAL_SERVICE: &str = if OFFICE { "xmission-office-dev" } else { "xmission" };
pub const AGENT_NAME: &str = if OFFICE { "xmission-office" } else { "xmission" };
pub const AGENT_PORT: u16 = if OFFICE { 43868 } else { 43858 };
pub const INSTANCE_PORT: u16 = if OFFICE { 43867 } else { 43857 };
pub const DATA_ENV: &str = if OFFICE { "XMISSION_OFFICE_DATA_DIR" } else { "XMISSION_DATA_DIR" };
pub fn data_override() -> Option<PathBuf> { std::env::var_os(DATA_ENV).map(PathBuf::from) }

/// A portable profile is selected only by its Office marker, never by original data.
pub fn select_office_directory(explicit:Option<PathBuf>,executable_directory:Option<&std::path::Path>,fallback:&std::path::Path)->Result<PathBuf,String>{
    if let Some(path)=explicit{return Ok(path);}
    if let Some(parent)=executable_directory{
        let portable=parent.join("OfficeData");
        let marker=portable.join("office-product.json");
        if marker.exists(){
            let identity=std::fs::read_to_string(marker).map_err(|e|e.to_string())?;
            if identity.trim()!=IDENTIFIER{return Err("exe 旁的数据目录不是有效的 Office 副本，未打开任何其他数据".into());}
            return Ok(portable);
        }
    }
    Ok(fallback.to_path_buf())
}

pub fn office_data_directory()->Result<PathBuf,String>{
    let fallback=dirs_fallback()?;
    let exe=std::env::current_exe().map_err(|e|e.to_string())?;
    select_office_directory(data_override(),exe.parent(),&fallback)
}

fn dirs_fallback()->Result<PathBuf,String>{
    // Keep startup, diagnostics and one-shot commands on the same explicit resolution path.
    let roaming=std::env::var_os(if cfg!(windows){"APPDATA"}else{"HOME"}).ok_or("无法找到办公数据目录")?;
    #[cfg(windows)]
    return Ok(PathBuf::from(roaming).join(IDENTIFIER));
    #[cfg(target_os="macos")]
    return Ok(PathBuf::from(roaming).join("Library/Application Support").join(IDENTIFIER));
    #[cfg(all(not(windows),not(target_os="macos")))]
    return Ok(std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(||PathBuf::from(roaming).join(".local/share")).join(IDENTIFIER));
}
