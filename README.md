# LiuFlow

LiuFlow 是規劃中的 Windows 輸入法。首要目標是在目前應用程式的文字欄位內顯示與更新真正的 TSF 組字範圍，並在一般使用者帳號下完成部署、啟用與移除。現階段尚未實作輸入法，也尚未證明公司環境可載入。

## 已確認的輸入行為

- 肥模式保留英文原碼的大小寫與完整長度；`Cache`、`SpringBoot` 等字串可原位刪改。Enter 提交原碼一次並維持肥模式，提交用的 Enter 不送給宿主。
- 有組字時短按 Shift，先提交原碼再切英模式；下一次短按只切回肥模式。空組字時照既有規則切換。
- 中文字碼加 Space、數字與 V/S/R/F 選字、W 字碼、Esc、Backspace、逗號命令、同音字／注音入口及常見快捷鍵保留原行為。
- 原碼固定半形；新增原碼標點先限於 `, . ; '`。不擴充長字碼詞庫。
- 組字須處理選取文字、同視窗換欄位、前景切換及宿主主動終止；失效工作不得落到新欄位或重送。

## 第一階段：可行性原型

先以獨立識別碼與可移除的測試註冊驗證以下事項，再決定完整輸入引擎及字庫接入方式：

1. **一般帳號部署**：記錄未提權狀態與原有輸入法設定；逐步驗證 COM、TSF profile、category 註冊，確認測試 DLL 確實由宿主載入，最後完整移除。測試過程不更動既有 UCL_LIU 註冊或預設輸入來源。
2. **真正行內組字**：在支援的測試欄位輸入 `SpringBoot`，觀察 TSF composition 的開始、更新與結束；測試刪改、Enter 提交、Esc 取消及原有選取文字的處置。畫面出現文字或註冊鍵存在，都不足以單獨通過。
3. **按鍵與生命週期**：確認快速輸入後立刻 Enter 不重送、不漏字；切欄位、切視窗及宿主終止組字時，舊工作不再修改文字。
4. **環境差異**：分別記錄私人與公司電腦的結果。私人電腦通過，不推定公司政策允許載入或使用。

第一階段通過條件是一般帳號能註冊、啟用、由實際宿主載入、完成組字預覽／提交／取消，並可移除測試註冊。未達成前不將 LiuFlow 宣稱為可用輸入法。

## 實作方向與目前限制

Rust 原生 TSF 是目前建議的原型方向，尚非已核定的完整架構。原型應先隔離 COM／TSF 載入與組字生命週期，之後再決定候選、命令、設定和既有字庫的接入方式；字庫優先由使用者匯入其有權使用的資料。

目前本機命令搜尋尚未找到 `rustc`、`cargo`、`cl` 或 `msbuild`，常見位置也未找到 Rust 與 Windows SDK。尚未安裝工具鏈、建立程式骨架或執行 TSF 註冊。開始可執行原型前，需先確認可用的 Windows 編譯工具鏈及其使用者層級安裝方式。

## 參考

- [Microsoft：TSF Compositions](https://learn.microsoft.com/en-us/windows/win32/tsf/compositions)
- [Microsoft：Text Service Registration](https://learn.microsoft.com/en-us/windows/win32/tsf/text-service-registration)
- [Microsoft：ITfContextComposition::StartComposition](https://learn.microsoft.com/en-us/windows/win32/api/msctf/nf-msctf-itfcontextcomposition-startcomposition)
- [Rust：Windows MSVC 平台需求](https://doc.rust-lang.org/rustc/platform-support/windows-msvc.html)

既有 UCL_LIU 專案的行內組字設計草案僅作為需求及相容性參考，不代表 LiuFlow 沿用該架構。
