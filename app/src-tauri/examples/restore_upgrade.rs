//! Restore a verified upgrade backup to a fresh, offline workspace.
use std::path::PathBuf;
fn main() {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [source, destination] = args.as_slice() else {
        eprintln!("用法：restore_upgrade <升级备份目录> <尚不存在的恢复目录>");
        std::process::exit(2);
    };
    match worksinan_lib::upgrade::restore_into_new(source,destination){
        Ok((version,documents,outputs))=>println!("已在新目录恢复 schema v{version}，{documents} 个文档及配置文件，{outputs} 个产物。未切换工作区。请在启用调度前核对原目录引用、凭据和升级后的增量。"),
        Err(error)=>{eprintln!("未完成恢复，请勿使用目标目录：{error}"); std::process::exit(1);}
    }
}
