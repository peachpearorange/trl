//! File access for dev tools. Native dev builds read/write repository files
//! directly (paths relative to the crate root). Web dev builds keep files in
//! `localStorage` and also offer each saved file as a browser download so it
//! can be copied into the repo.

#[cfg(not(target_arch = "wasm32"))]
fn root() -> std::path::PathBuf { std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")) }

/// File names (not paths) in `dir` with extension `ext`, newest first.
pub fn list(dir: &str, ext: &str) -> Vec<String> {
  #[cfg(not(target_arch = "wasm32"))]
  {
    let mut files: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(root().join(dir))
      .ok()
      .into_iter()
      .flat_map(|rd| rd.filter_map(Result::ok))
      .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some(ext))
      .map(|e| {
        let t = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
        (t, e.file_name().to_string_lossy().to_string())
      })
      .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files.into_iter().map(|(_, n)| n).collect()
  }
  #[cfg(target_arch = "wasm32")]
  {
    let mut names: Vec<String> = Vec::new();
    if let Some(ls) = local_storage() {
      let prefix = format!("trl:{dir}/");
      let n = ls.length().unwrap_or(0);
      for i in 0..n {
        if let Ok(Some(k)) = ls.key(i)
          && let Some(name) = k.strip_prefix(&prefix)
          && name.ends_with(&format!(".{ext}"))
        {
          names.push(name.to_string());
        }
      }
    }
    // Files shipped with the build (embedded assets) are listed too.
    if let Some(rel) = dir.strip_prefix("assets/") {
      for p in crate::engine::assets::list_assets(rel) {
        if let Some(name) = p.rsplit('/').next()
          && name.ends_with(&format!(".{ext}"))
          && !names.iter().any(|n| n == name)
        {
          names.push(name.to_string());
        }
      }
    }
    names.sort();
    names
  }
}

pub fn read_bytes(dir: &str, name: &str) -> Option<Vec<u8>> {
  #[cfg(not(target_arch = "wasm32"))]
  {
    std::fs::read(root().join(dir).join(name)).ok()
  }
  #[cfg(target_arch = "wasm32")]
  {
    if let Some(ls) = local_storage()
      && let Ok(Some(v)) = ls.get_item(&format!("trl:{dir}/{name}"))
    {
      return base64_decode(&v);
    }
    dir.strip_prefix("assets/").and_then(|rel| crate::engine::assets::try_load_asset_bytes(&format!("{rel}/{name}")))
  }
}

pub fn read_string(dir: &str, name: &str) -> Option<String> {
  read_bytes(dir, name).and_then(|b| String::from_utf8(b).ok())
}

/// Write a file; returns a human-readable location.
pub fn write(dir: &str, name: &str, data: &[u8]) -> Result<String, String> {
  #[cfg(not(target_arch = "wasm32"))]
  {
    let d = root().join(dir);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let p = d.join(name);
    std::fs::write(&p, data).map_err(|e| e.to_string())?;
    Ok(p.display().to_string())
  }
  #[cfg(target_arch = "wasm32")]
  {
    let ls = local_storage().ok_or("localStorage unavailable")?;
    ls.set_item(&format!("trl:{dir}/{name}"), &base64_encode(data)).map_err(|_| "localStorage full".to_string())?;
    download(name, data);
    Ok(format!("localStorage + download ({dir}/{name})"))
  }
}

#[cfg(target_arch = "wasm32")]
fn local_storage() -> Option<web_sys::Storage> { web_sys::window()?.local_storage().ok()? }

#[cfg(target_arch = "wasm32")]
fn download(name: &str, data: &[u8]) {
  use wasm_bindgen::JsCast;
  let Some(doc) = web_sys::window().and_then(|w| w.document()) else { return };
  let arr = js_sys::Uint8Array::from(data);
  let parts = js_sys::Array::new();
  parts.push(&arr.buffer());
  let Ok(blob) = web_sys::Blob::new_with_buffer_source_sequence(&parts) else { return };
  let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else { return };
  if let Ok(a) = doc.create_element("a")
    && let Ok(a) = a.dyn_into::<web_sys::HtmlAnchorElement>()
  {
    a.set_href(&url);
    a.set_download(name);
    a.click();
  }
  let _ = web_sys::Url::revoke_object_url(&url);
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn base64_encode(data: &[u8]) -> String {
  let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
  for chunk in data.chunks(3) {
    let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
    let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
    for i in 0..4 {
      if i <= chunk.len() {
        out.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
      } else {
        out.push('=');
      }
    }
  }
  out
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
  let mut out = Vec::with_capacity(s.len() / 4 * 3);
  let vals: Vec<u8> = s.bytes().filter(|c| *c != b'=').map(|c| B64.iter().position(|b| *b == c).map(|p| p as u8)).collect::<Option<_>>()?;
  for chunk in vals.chunks(4) {
    let mut n = 0u32;
    for (i, v) in chunk.iter().enumerate() {
      n |= u32::from(*v) << (18 - 6 * i);
    }
    let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
    out.extend_from_slice(&bytes[..chunk.len().saturating_sub(1)]);
  }
  Some(out)
}

#[cfg(test)]
mod tests {
  #[test]
  fn base64_roundtrip() {
    for data in [&b""[..], b"a", b"ab", b"abc", b"hello world!", &[0, 255, 128, 7]] {
      assert_eq!(super::base64_decode(&super::base64_encode(data)).unwrap(), data);
    }
  }
}
