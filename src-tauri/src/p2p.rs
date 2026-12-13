// PecaList — GPL-3.0-or-later
use std::{collections::HashMap, io::{BufRead, BufReader, Read, Write}, process::{Child, ChildStdin, Command, Stdio}, sync::{Arc, Mutex, mpsc}, time::{Duration, Instant}};
use serde_json::{Value,json};
#[cfg(windows)] use std::os::windows::process::CommandExt;

type Reply=Result<Value,String>;
#[derive(Default)] struct Shared { view:Value, pending:HashMap<u64,mpsc::Sender<Reply>>, ended:bool }
struct Worker { child:Child, input:ChildStdin, shared:Arc<Mutex<Shared>>, next:u64, _lock:std::fs::File }
#[derive(Default)] pub struct P2p(Mutex<Option<Worker>>);
fn hidden(c:&mut Command)->&mut Command { #[cfg(windows)] c.creation_flags(0x08000000); c }

fn runtime(app:&tauri::AppHandle)->Result<std::path::PathBuf,String>{
 let dir=super::store_path(app,"p2p")?.parent().unwrap().join("p2p-runtime").join(include_str!("../p2p-runtime-id.txt").trim());
 if dir.join("ready").exists()&&dir.join("node.exe").exists(){remove_old_runtimes(&dir);return Ok(dir)}
 std::fs::create_dir_all(&dir).map_err(|e|e.to_string())?;
 let zip=dir.join("runtime.zip");std::fs::write(&zip,include_bytes!("../p2p-runtime.zip")).map_err(|e|e.to_string())?;
 let output=hidden(Command::new("powershell.exe").args(["-NoProfile","-NonInteractive","-Command","$ErrorActionPreference='Stop'; Expand-Archive -LiteralPath $env:PECALIST_RUNTIME_ZIP -DestinationPath $env:PECALIST_RUNTIME_DEST -Force"])).env("PECALIST_RUNTIME_ZIP",&zip).env("PECALIST_RUNTIME_DEST",&dir).output().map_err(|e|format!("P2Pの初回準備に失敗しました: {e}"))?;
 if !output.status.success(){return Err("P2P実行環境を展開できませんでした。P2PをOFFにして再試行してください".into())}
 let _=std::fs::remove_file(zip);std::fs::write(dir.join("ready"),b"1").map_err(|e|e.to_string())?;remove_old_runtimes(&dir);Ok(dir)
}

/// 前の版の P2P の部品（展開すると1つ約130MB）を消す。部品の中身が変わった版は別のフォルダに展開するので、
/// 消さないと版を上げるたびにたまっていく。動いている古い PecaList が使っていて消せなければ、そのまま（次の起動で消す）
fn remove_old_runtimes(current:&std::path::Path){
 let (Some(parent),Some(name))=(current.parent(),current.file_name()) else {return};
 let Ok(entries)=std::fs::read_dir(parent) else {return};
 for e in entries.flatten(){ if e.file_name()!=name && e.file_type().map(|t|t.is_dir()).unwrap_or(false){ let _=std::fs::remove_dir_all(e.path()); } }
}
impl Worker {
 fn start(app:&tauri::AppHandle)->Result<Self,String>{
  let data=super::store_path(app,"p2p")?.parent().unwrap().join("p2p-data");std::fs::create_dir_all(&data).map_err(|e|e.to_string())?;
  let mut options=std::fs::OpenOptions::new();options.create(true).read(true).write(true);
  #[cfg(windows)] {use std::os::windows::fs::OpenOptionsExt;options.share_mode(0);}
  let lock=options.open(data.join("running.lock")).map_err(|_|"同じ設定のPecaListでP2P共有が既に起動しています".to_string())?;
  let root=runtime(app)?;
  let mut cmd=Command::new(root.join("node.exe"));cmd.arg(root.join("bridge.mjs")).arg(data).env_remove("NODE_OPTIONS").env_remove("NODE_PATH").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
  let mut child=hidden(&mut cmd).spawn().map_err(|e|format!("P2Pを起動できません: {e}"))?;
  let input=child.stdin.take().unwrap();let output=child.stdout.take().unwrap();let shared=Arc::new(Mutex::new(Shared::default()));let reader=shared.clone();let (tx,rx)=mpsc::channel();
  std::thread::spawn(move||{
   let mut ready=Some(tx);let mut input=BufReader::new(output);
   loop {let mut bytes=Vec::new();match input.by_ref().take(4194305).read_until(b'\n',&mut bytes){Ok(0)|Err(_)=>break,Ok(_)=>{}}
    if bytes.len()>4194304||!bytes.ends_with(b"\n"){break}
    if let Ok(m)=serde_json::from_slice::<Value>(&bytes){let mut s=reader.lock().unwrap();match m["type"].as_str(){
     Some("ready")=>{if let Some(t)=ready.take(){let _=t.send(());}},
     Some("state")=>s.view=m["data"].clone(),
     Some("response")=>{if let Some(id)=m["id"].as_u64(){if let Some(t)=s.pending.remove(&id){let result=if let Some(e)=m["error"].as_str(){Err(e.to_string())}else{Ok(m["data"].clone())};let _=t.send(result);}}},
     Some("error")=>s.view=json!({"error":m["error"]}), _=>{}
    }}
   }
   let mut s=reader.lock().unwrap();s.ended=true;s.view=json!({"error":"P2P通信が終了しました。OFFにして再接続してください"});s.pending.clear();
  });
  if rx.recv_timeout(Duration::from_secs(15)).is_err(){let _=child.kill();let _=child.wait();return Err("P2Pの起動に失敗しました".into())}
  Ok(Self{child,input,shared,next:0,_lock:lock})
 }
 fn request(&mut self,mut m:Value)->Reply{
  self.next+=1;let id=self.next;m["id"]=json!(id);let(tx,rx)=mpsc::channel();
  {let mut s=self.shared.lock().unwrap();if s.ended{return Err("P2P通信が終了しています".into())}s.pending.insert(id,tx);}
  let write=serde_json::to_writer(&mut self.input,&m).map_err(|e|e.to_string()).and_then(|_|self.input.write_all(b"\n").map_err(|e|e.to_string())).and_then(|_|self.input.flush().map_err(|e|e.to_string()));
  let result=match write {Err(e)=>Err(e),Ok(())=>rx.recv_timeout(Duration::from_secs(12)).map_err(|_|"P2P操作がタイムアウトしました".to_string()).and_then(|v|v)};
  self.shared.lock().unwrap().pending.remove(&id);result
 }
 fn stop(&mut self){let _=self.request(json!({"method":"shutdown"}));let end=Instant::now()+Duration::from_secs(3);while Instant::now()<end {if self.child.try_wait().ok().flatten().is_some(){return}std::thread::sleep(Duration::from_millis(30));}let _=self.child.kill();let _=self.child.wait();}
}
impl Drop for Worker {fn drop(&mut self){let _=self.child.kill();let _=self.child.wait();}}
impl P2p {pub fn shutdown(&self){if let Some(mut w)=self.0.lock().unwrap().take(){w.stop();}}}

#[tauri::command] pub fn p2p_state(state:tauri::State<'_,P2p>)->Value{
 let Ok(guard)=state.0.try_lock() else {return json!({"enabled":false,"preparing":true})};
 match guard.as_ref(){Some(w)=>{let s=w.shared.lock().unwrap();json!({"enabled":true,"data":s.view})},None=>json!({"enabled":false})}
}
#[tauri::command] pub async fn p2p_action(app:tauri::AppHandle,action:String,peercast:Option<String>,channel_id:Option<String>,blocked:Option<Vec<String>>,hide_listeners:Option<bool>)->Reply{
 tauri::async_runtime::spawn_blocking(move||{
  use tauri::Manager;let service=app.state::<P2p>();let mut guard=service.0.lock().unwrap();
  if action=="disable"{if let Some(mut w)=guard.take(){w.stop();}return Ok(json!({"ok":true}))}
  if action=="enable"{let blocked=blocked.unwrap_or_default();if blocked.len()>512||blocked.iter().any(|k|k.len()!=60){return Err("掲載者ブロックの設定が正しくありません".into())}if guard.is_none(){*guard=Some(Worker::start(&app)?);}return guard.as_mut().unwrap().request(json!({"method":"configure","peercast":peercast.unwrap_or_else(||"localhost:7144".into()),"blocked":blocked,"hideListeners":hide_listeners.unwrap_or(false)}));}
  if !["start","stop"].contains(&action.as_str()){return Err("P2P操作が正しくありません".into())}
  let w=guard.as_mut().ok_or("先にP2P共有をONにしてください")?;
  w.request(json!({"method":action,"channelId":channel_id}))
 }).await.map_err(|e|e.to_string())?
}

// ---- P2P の掲載の接続先の確認 ----
// 掲載の接続先（配信者のペカステ）は自己申告なので、偽の掲載なら関係ない人の IP が書いてあるかもしれない。
// 再生・録画の前に、そのペカステの /channel/ID に PCP の形で聞き、そのチャンネルを本当に持っているか確かめる。
// ペカステは、持っていれば 200（リレーがいっぱいなら 503）、なければ 404 を返す（本家 PCPOutputStream.cs）。
// 聞くのは1回だけで、返事の見出しを読んだらすぐ切る。

/// 公開の IPv4 と、そのポートか（家の中の住所などは聞きに行かない。P2P 側の publicEndpoint と同じ決まり）
fn public_endpoint(tip:&str)->Option<std::net::SocketAddrV4>{
 let addr:std::net::SocketAddrV4=tip.parse().ok()?;
 if addr.port()==0 {return None}
 let [a,b,c,_]=addr.ip().octets();
 let private=a==0||a==10||a==127||a>=224||(a==100&&(64..=127).contains(&b))||(a==169&&b==254)||(a==172&&(16..=31).contains(&b))||(a==192&&(b==168||b==0))||(a==198&&(b==18||b==19||(b==51&&c==100)))||(a==203&&b==0&&c==113);
 if private {None} else {Some(addr)}
}

/// ペカステの返事の見出しから、そのチャンネルを持っているかを判断する
fn has_channel(head:&str,id:&str)->bool{
 let mut lines=head.split("\r\n");
 let status=lines.next().unwrap_or("");
 let mut parts=status.split_whitespace();
 if !parts.next().is_some_and(|p|p.starts_with("HTTP/")) {return false}
 if !matches!(parts.next(),Some("200")|Some("503")) {return false}
 // チャンネルIDが書いてあれば、聞いたものと同じか確かめる
 for line in lines {
  if let Some((name,value))=line.split_once(':') {
   if name.trim().eq_ignore_ascii_case("x-peercast-channelid") {return value.trim().eq_ignore_ascii_case(id)}
  }
 }
 true
}

fn check_endpoint(tip:&str,id:&str)->bool{
 use std::net::TcpStream;
 if id.len()!=32||!id.bytes().all(|b|b.is_ascii_hexdigit()) {return false}
 let Some(addr)=public_endpoint(tip) else {return false};
 let timeout=Duration::from_secs(3);
 let Ok(mut s)=TcpStream::connect_timeout(&addr.into(),timeout) else {return false};
 let _=s.set_read_timeout(Some(timeout));let _=s.set_write_timeout(Some(timeout));
 let request=format!("GET /channel/{} HTTP/1.0\r\nx-peercast-pcp:1\r\nUser-Agent: PecaList\r\n\r\n",id.to_ascii_uppercase());
 if s.write_all(request.as_bytes()).is_err() {return false}
 let mut head=Vec::new();let mut buf=[0u8;1024];
 let started=Instant::now();
 while head.len()<8192&&started.elapsed()<timeout {
  match s.read(&mut buf){Ok(0)|Err(_)=>break,Ok(n)=>head.extend_from_slice(&buf[..n])}
  if head.windows(4).any(|w|w==b"\r\n\r\n") {break}
 }
 let _=s.shutdown(std::net::Shutdown::Both);
 has_channel(&String::from_utf8_lossy(&head),id)
}

#[tauri::command] pub async fn p2p_check_endpoint(tip:String,channel_id:String)->bool{
 tauri::async_runtime::spawn_blocking(move||check_endpoint(&tip,&channel_id)).await.unwrap_or(false)
}

#[cfg(test)]
mod tests {
 use super::*;
 const ID:&str="0123456789ABCDEF0123456789ABCDEF";
 #[test] fn endpoint_must_be_public_ipv4(){
  assert!(public_endpoint("8.8.8.8:7144").is_some());
  for bad in ["192.168.1.2:7144","10.0.0.1:7144","127.0.0.1:7144","172.20.0.1:7144","8.8.8.8:0","example.com:7144","[::1]:7144","8.8.8.8"] {assert!(public_endpoint(bad).is_none(),"{bad}")}
 }
 #[test] fn judges_peercast_answers(){
  assert!(has_channel(&format!("HTTP/1.0 200 OK\r\nx-peercast-channelid: {ID}\r\nContent-Type:application/x-peercast-pcp\r\n\r\n"),ID));
  assert!(has_channel(&format!("HTTP/1.0 503 Service Unavailable\r\nx-peercast-channelid: {}\r\n\r\n",ID.to_lowercase()),ID));
  assert!(has_channel("HTTP/1.0 200 OK\r\n\r\n",ID),"IDを返さないペカキャストも持っているとみなす");
  assert!(!has_channel("HTTP/1.0 404 Not Found\r\n\r\n",ID));
  assert!(!has_channel("HTTP/1.0 200 OK\r\nx-peercast-channelid: FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF\r\n\r\n",ID),"違うチャンネル");
  assert!(!has_channel("SSH-2.0-OpenSSH_9.6\r\n",ID));
  assert!(!has_channel("",ID));
 }
}
