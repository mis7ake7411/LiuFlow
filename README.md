# LiuFlow

LiuFlow 目前是以 Rust 撰寫的可攜式輸入原型。第一階段先驗證本機字庫查詢、基本組字狀態與 Windows 宿主送字流程；它不是已完成的 Windows 輸入法，也沒有 COM／TSF 註冊或行內組字功能。

## 程式分層

- `src/core/` 處理字庫、組字狀態、注音資料解析及繁簡轉換，不依賴 Windows API；對應測試放在 `tests/core/`。
- `src/platform/windows/input/` 處理鍵盤按鍵與快捷鍵、焦點判定及遊戲模式辨識。這些模組只向 Windows 接合層提供判定結果。
- `src/platform/windows/` 的 `hook/` 與 `runtime/` 協調鍵盤事件、控制視窗及輸入狀態；`browser_focus/`、`send_text.rs`、`commit_queue/`、`candidate/`、`tray/` 分別處理瀏覽器焦點探測、送字、待送文字、候選視窗及系統匣。`dictionary_files/`、`custom_dictionary_storage/` 與 `custom_dictionary_editor/` 處理自訂字庫載入、安全儲存及編輯視窗。有私有單元測試的 Windows 模組將執行程式碼與 `tests.rs` 放在同一資料夾。

## Windows 原型

程式不內含字庫。打包時須明確提供你有權使用的 `liu.json`；程式啟動時預設讀取 `liuflow.exe` 旁的 `liu.json`，也可用第一個命令列參數指定其他字庫路徑。若執行檔旁有選用的 `custom.json`，啟動時也會載入並將同碼候選接在主字庫之後；格式為 `{"a":["自訂候選"]}` 這類字碼對候選陣列的 JSON 物件。自訂檔讀取或格式錯誤時會顯示原因，主字庫仍可使用。可從系統匣的「編輯自定詞庫」或中文模式的 `,,,box` 開啟編輯視窗；新增、修改、刪除、調整同碼候選順序後按「儲存」即可即時套用。儲存前會檢查檔案是否在編輯期間被其他程式改動；若有衝突，會保留編輯內容並提示重新處理。

啟動後按「啟用」，再於支援的可編輯文字欄位輸入英文字碼。預設為中文模式，混合輸入預設關閉；控制視窗可切換中文／英文模式及混合輸入。預設短按 Shift 切換中文／英文模式；若正在組字，會先送出原大小寫字碼一次。控制視窗也可改用 Ctrl+Space 切換；此方式會清除目前組字與待送文字，不送出原碼。切換鍵設定只在本次執行生效。英文模式會將按鍵交回宿主，不組字。混合輸入關閉時，原碼最多保留五個 ASCII 字碼字元；混合輸入開啟時可保留較長且區分大小寫的原碼。候選會顯示在獨立小視窗；空白送出目前頁首候選，數字 `0` 至 `5` 選取目前頁對應候選，Shift+Space 切換候選頁，Enter 送出完整原碼，Backspace 刪除一字，Esc 取消。Ctrl／Alt／Win 快捷鍵與 Shift+Enter 會交回宿主且保留目前組字。透過控制視窗切換模式或混合輸入會清除目前組字。控制視窗可停用或退出；退出時會解除鍵盤 hook。

中文模式可輸入 `,,,version` 查看版本資訊，或用 `,,,s`／`,,,l` 切換較窄／較寬的候選窗。輸入 `,,,+`／`,,,-` 可將候選窗與文字同步放大／縮小，每次 10%，範圍 30% 至 300%，預設 100%。預設為繁體輸出；輸入 `,,,c` 切換簡體輸出，`,,,t` 切回繁體輸出。候選維持字庫原文，送字時依當下模式轉換。這些指令在輸入最後一個字元時執行，不會送進文字欄位；其他 `,,,` 指令目前仍保留字首，可用 Esc 清除。

若要使用同音與注音查詢，請將 `pinyi.txt` 放在執行檔旁。輸入單引號加嘸蝦米碼，例如 `'a`，按空白展開該首候選的同音字；空白繼續翻頁，數字 `0` 至 `5` 選字。輸入 `';` 進入注音，再依標準注音鍵位輸入；聲調 `6`／`3`／`4`／`7` 完成查詢，一聲以空白查詢，再按空白或數字選字。例：`';zo6` 查「ㄈㄟˊ」、`';2jo4` 查「ㄉㄨㄟˋ」。Backspace 可刪改，Esc 取消；Enter 與短 Shift 不會將查詢命令送進文字欄位。缺少或無法解析 `pinyi.txt` 時，普通嘸蝦米仍可使用，查詢窗會提示缺少資料。

系統匣圖示提供啟用、停用、中文／英文模式、繁體／簡體輸出、編輯自定詞庫與退出；目前繁簡輸出模式也會顯示在圖示提示與控制視窗狀態中。輸出模式只在本次執行有效。如未看見圖示，請先檢查工作列的隱藏圖示區。

需要讓遊戲直接收到按鍵時，可在已啟用的中文模式輸入 `,,,lock`，或從系統匣勾選「遊戲模式」。切入後改為英文直通，暫停 Shift／Ctrl+Space 模式切換；輸入 `,,,unlock` 可解除，這串文字會照常進入目前程式。也可再次點選系統匣「遊戲模式」，或明確選擇中文／英文模式來解除；停用 LiuFlow 也會解除。遊戲模式設定只在本次執行有效。輸入 `,,,lock` 時，前四個字元 `,,,l` 仍會先執行既有的長候選窗指令。

標準 `Edit`／RichEdit 欄位沿用 Windows 焦點檢查；Notepad++ 的 Scintilla 編輯區另以有時限的唯讀查詢判定。其他控制項會以 Windows UI Automation 檢查目前焦點，只接受已啟用、非密碼且可寫的 Edit 欄位。探測失敗或逾時時，按鍵會交回原程式，不會從字碼中途接管；同一視窗之後發生新的焦點事件時，可解除先前的探測失敗封鎖，下一次輸入仍須通過焦點檢查。混合輸入關閉時，第六個及之後的字碼字元會被攔截但不加入原碼；開啟混合輸入後，可用 Enter 提交長原碼。Space 只有在有候選時才會送出候選；沒有候選時會取消組字且不重送按鍵。送字前會再次核對前景視窗與焦點；`SendInput` 回報部分送入或焦點改變時不會自動重送。模式、繁簡輸出、混合輸入及候選窗縮放只在本次執行生效，不會永久儲存。長字碼詞庫、持久化設定、第二階段行內組字及正式安裝都不在本原型範圍。使用者已在私人電腦確認較早封裝版本的標題、記事本、Chrome 網址列與網頁搜尋框的基本輸入、候選與送字，並確認 Notepad++ 基本輸入正常；Store 新啟動時的焦點恢復、候選窗縮放及其他欄位、焦點切換路徑仍須分別驗證。

### 在開發電腦上建置與打包

在專案根目錄開啟一般權限 PowerShell。若尚未安裝本專案的本機 Rust 工具鏈，先執行一次設定，再指定你自己的字庫檔案打包：

```powershell
.\scripts\setup-rust.ps1
.\scripts\package-windows.ps1 -DictionaryPath .\docs\liu.json
```

封裝腳本會使用專案本機工具鏈，以 `--locked --release` 建置，並將執行檔與你明確指定的字庫複製到 `target\release\portable\`。`docs\liu.json` 只是命令範例中的本機路徑；腳本不會自動讀取或封裝它。請將該參數換成你有權使用的字庫路徑。

要提供同音／注音查詢，可明確加上 `-PinyinPath`，例如 `.\scripts\package-windows.ps1 -DictionaryPath .\docs\liu.json -PinyinPath .\docs\pinyi.txt`。這會多附一份 `pinyi.txt`，不會將字庫內嵌進執行檔。已有 `pinyi.txt` 的封裝需再次明確指定來源；資料夾若含 `custom.json` 等使用者檔案，腳本會保留資料夾並停止覆蓋，請將新版本放入另一個資料夾。

首次建置後，把 `target\release\portable\` 資料夾複製到一般使用者帳戶可寫入的位置，雙擊其中的 `liuflow.exe` 即可啟動；不需要在使用端安裝 Rust、系統管理員權限、TSF 註冊或安裝程序。若要指定其他字庫，可在 PowerShell 中以第一個參數啟動，例如：

```powershell
.\liuflow.exe "D:\Dictionaries\other-liu.json"
```

使用控制視窗的「退出」結束程式後，可用檔案總管刪除整個 `portable` 資料夾以移除這份拷貝。Chrome 網址列與網頁搜尋框的基本輸入已在私人電腦測通；其他瀏覽器欄位與自訂文字控制項仍取決於宿主提供的焦點資訊。公司環境相容性、完整 UCL 功能對等及新增的遊戲模式操作都尚未經實際桌面驗收。

Windows 建置與測試使用專案本機 `.tools` 工具鏈。在專案根目錄 PowerShell 中，可執行：

```powershell
.\scripts\use-rust.ps1
cargo test
cargo build --locked --release
```

這只設定目前 PowerShell 視窗的 `CARGO_HOME`、`RUSTUP_HOME` 與 `PATH`，不修改使用者或系統的永久 PATH。執行檔建置在 `target\release\liuflow.exe`。

## Linux 核心驗證

字庫與狀態機位於跨平台的 `src/core/`，可在 Ubuntu WSL 執行測試。於專案根目錄 Bash 執行：

```bash
bash scripts/setup-rust-linux.sh
source scripts/use-rust-linux.sh
cargo test --no-default-features --test core
cargo check --target x86_64-unknown-linux-gnu --lib
```

Linux 桌面輸入層尚未實作；上述命令只驗證共用核心，不代表 Linux 桌面輸入可用。
