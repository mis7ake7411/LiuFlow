# LiuFlow

LiuFlow 目前是以 Rust 撰寫的可攜式輸入原型。第一階段先驗證本機字庫查詢、基本組字狀態與 Windows 宿主送字流程；它不是已完成的 Windows 輸入法，也沒有 COM／TSF 註冊或行內組字功能。

## Windows 原型

程式不內含字庫。請將有權使用的 `liu.json` 放在本機，再把檔案路徑傳給執行檔。從專案根目錄的一般權限 PowerShell 執行：

```powershell
.\target\release\liuflow.exe .\docs\liu.json
```

啟動後按「啟用」，再於支援的可編輯文字欄位輸入英文字碼。預設為中文模式，混合輸入預設關閉；控制視窗可切換中文／英文模式及混合輸入。短按 Shift 也會切換中文／英文模式；若正在組字，會先送出原大小寫字碼一次。英文模式會將按鍵交回宿主，不組字。混合輸入關閉時，原碼最多保留五個 ASCII 字碼字元；混合輸入開啟時可保留較長且區分大小寫的原碼。候選會顯示在獨立小視窗；空白送出目前頁首候選，數字 `0` 至 `5` 選取目前頁對應候選，Shift+Space 切換候選頁，Enter 送出完整原碼，Backspace 刪除一字，Esc 取消。Ctrl／Alt／Win 快捷鍵與 Shift+Enter 會交回宿主且保留目前組字。透過控制視窗切換模式或混合輸入會清除目前組字。控制視窗可停用或退出；退出時會解除鍵盤 hook。

目前只攔截標準 `Edit`／RichEdit 類文字欄位，並略過密碼及唯讀欄位。混合輸入關閉時，第六個及之後的字碼字元會被攔截但不加入原碼；開啟混合輸入後，可用 Enter 提交長原碼。Space 只有在有候選時才會送出候選；沒有候選時會取消組字且不重送按鍵。送字前會再次核對前景視窗與焦點；`SendInput` 回報部分送入或焦點改變時不會自動重送。模式及混合輸入選項只在本次執行生效，不會永久儲存。進階命令、長字碼詞庫、設定、第二階段行內組字及正式安裝都不在本原型範圍。實際宿主按鍵操作仍待驗證，請勿把編譯及單元測試結果當成可用性結論。

Windows 建置與測試使用專案本機 `.tools` 工具鏈。在專案根目錄開啟一般權限 PowerShell：

```powershell
.\scripts\use-rust.ps1
cargo test
cargo build --release
```

這只設定目前 PowerShell 視窗的 `CARGO_HOME`、`RUSTUP_HOME` 與 `PATH`，不修改使用者或系統的永久 PATH。執行檔建置在 `target\release\liuflow.exe`。新電腦可先執行 `scripts/setup-rust.ps1` 安裝專案本機工具鏈。

## Linux 核心驗證

字庫與狀態機位於跨平台的 `src/core/`，可在 Ubuntu WSL 執行測試。於專案根目錄 Bash 執行：

```bash
bash scripts/setup-rust-linux.sh
source scripts/use-rust-linux.sh
cargo test --no-default-features --test core
cargo check --target x86_64-unknown-linux-gnu --lib
```

Linux 桌面輸入層尚未實作；上述命令只驗證共用核心，不代表 Linux 桌面輸入可用。
