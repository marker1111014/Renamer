# Renamer 重新命名工具 (v2.0 Rust Edition)

![Rust](https://img.shields.io/badge/Rust-1.95%2B-orange?logo=rust)
![GUI](https://img.shields.io/badge/GUI-Slint%20(winit%20%2B%20femtovg)-blue)
![Tests](https://img.shields.io/badge/Tests-29%20Passed-brightgreen)
![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-lightgrey?logo=windows)

極速瞬開、單檔精簡、零外部依賴的現代化桌面批次檔案重新命名工具。以 **Rust + Slint** 全面重寫，免去直譯器與單檔自解壓延遲，並具備可組合命名管線、零遺失兩階段交易與資源回收桶安全覆蓋機制。

---

## 🌟 主要功能特色

### 1. ⚡ 極速啟動與流暢雙欄即時預覽
* **原生編譯單一執行檔**：無需 Python 環境、無需啟動解壓縮暫存檔，雙擊即開。
* **虛擬化清單 (`ListView`)**：僅渲染可視範圍，同時顯示原始檔名、所屬目錄與目標新檔名，處理大量檔案依然流暢。
* **智慧狀態著色與即時代號**：
  * 🟢 **薄荷綠 (`#4EC9B0`)**：名稱即將變更的檔案。
  * ⚪ **暗灰色 (`#8A8A8A`)**：維持原名或取消勾選（停用）的檔案。
  * 🔴 **亮紅色 (`#FF6B6B`)**：同目錄重複目標檔名衝突，或包含 Windows 禁止字元／系統保留名稱（`CON`、`NUL`、`COM1`…）之警示。

### 2. 🧩 簡易模式 & 進階可組合管線 (Pipeline)
* **簡易模式**：保留最直覺的「刪除前綴字數 / 全刪」、「前置詞（支援保留空格）」、「起始數字」與「自動補零」。
* **進階管線**：自由啟閉與組合多種批次規則：
  * **修剪字數**：刪除開頭 / 結尾 N 字元或全刪原名（完整支援 UTF-8 中文多字節字元）。
  * **尋找與取代**：支援純文字、區分大小寫與完整正規表達式 (`Regex` + `$1` 捕獲群組)。
  * **流水編號**：可自訂起始數字、步進值、自動補零以及置於開頭或結尾。
  * **前後綴、大小寫與副檔名**：獨立設定前後綴詞、檔名大小寫（全小寫／全大寫／字首大寫）與副檔名轉換／批次取代。

### 3. 🛡️ 零遺失兩階段交易與安全覆蓋防護
* **執行前強阻擋**：不合法檔名與同批目標重複衝突（含 Windows NTFS 大小寫不敏感比對）於執行前即強制攔截。
* **原始 ➔ 暫存 ➔ 目標雙階段搬移**：徹底避免檔名互換或循環更名時的互相覆蓋。
* **可逆備份 + 資源回收桶安全覆蓋**：選擇覆蓋既存檔案時，先將舊檔移至可逆暫存路徑；若後續檔案失敗或中途取消，**連同被覆蓋的舊檔一併 100% 完整回滾還原**；唯有整批順利完成後才將舊檔移入系統資源回收桶。
* **批次衝突處理**：衝突對話框支援「覆蓋此檔」、「全部覆蓋」、「略過此檔」、「全部略過」與「取消作業」。

### 4. ↶ 安全復原 (`Ctrl+Z`) 與背景掃描
* **成功提交式 Undo 堆疊**：僅在復原實際成功後才彈出歷史紀錄，取消或失敗不會遺失復原點。
* **非阻塞背景作業**：資料夾遞迴掃描（支援副檔名篩選與過濾 `.git` / `Thumbs.db` / `desktop.ini` / `.DS_Store`）與大批更名皆於背景執行緒處理，支援隨時中止與視窗關閉保護。
* **原生 Windows 整合**：支援暗黑標題列、命令列傳參啟動（拖放檔案至 `.exe` 圖示或右鍵「傳送到」）、長路徑 (`longPathAware`) 與預設集儲存（`%APPDATA%\Renamer\settings.json`）。

---

## 📂 專案架構

```text
Renamer/
├── Cargo.toml                         # Cargo Workspace 與 Release 瘦身設定
├── Cargo.lock                         # 鎖定依賴版本確保建置可重現
├── favicon.ico                        # 應用程式圖示（內嵌至 Windows .exe）
├── .github/workflows/                 # GitHub Actions 測試與單檔 Release 自動化
└── crates/
    ├── renamer-core/                  # 純核心商務邏輯（零 GUI 依賴）
    │   ├── src/
    │   │   ├── error.rs               # 強型別錯誤定義
    │   │   ├── model.rs               # 檔案清單、啟用與個別規則覆寫模型
    │   │   ├── rules.rs               # 簡易／可組合改名管線與預覽運算
    │   │   ├── scanner.rs             # 可取消的背景目錄掃描與過濾
    │   │   ├── sorting.rs             # 自然排序 (Natural Sort) 與屬性排序
    │   │   ├── transaction.rs         # 兩階段交易、可逆覆蓋備份、Rollback 與 Undo
    │   │   └── validation.rs          # Windows 檔名合法性檢查與衝突鍵正規化
    │   └── tests/                     # 跨平台核心整合測試 (25 項)
    └── renamer-gui/                   # Slint 桌面前端與 Windows 整合
        ├── build.rs                   # Slint 編譯與 Windows 圖示／Manifest 嵌入
        ├── ui/                        # .slint 深色主題、虛擬列表、選單與對話框
        ├── src/
        │   ├── config.rs              # 設定與預設集 JSON 持久化
        │   ├── controller.rs          # 無頭可測試 UI 狀態控制器
        │   ├── windows_native.rs      # Windows DWM 深色標題列整合
        │   └── main.rs                # 視窗生命週期、拖放接取與背景任務通訊
        └── tests/                     # 控制器與設定持久化測試 (4 項)
```

---

## 🚀 開發與建置指令

### 1. 環境需求
* Rust 工具鏈 **1.95** 或以上（含 `rustfmt`、`clippy`）
* Windows 目標端僅需內建系統程式庫，無需額外安裝 Runtime

### 2. 執行靜態檢查與自動化測試
```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

### 3. 本機執行與發行打包
```bash
# 開發模式啟動
cargo run --bin Renamer

# 建置極致瘦身版 Release 單一執行檔
cargo build --release --bin Renamer
```
建置完成後，獨立執行檔位於 `target/release/Renamer.exe`（Windows）或 `target/release/Renamer`（Linux）。
