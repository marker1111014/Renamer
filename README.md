# renamer 重新命名工具 (v2.2 Rust Edition)

![Rust](https://img.shields.io/badge/Rust-1.95%2B-orange?logo=rust)
![GUI](https://img.shields.io/badge/GUI-Slint%20(winit%20%2B%20femtovg)-blue)
![Tests](https://img.shields.io/badge/Tests-30%20Passed-brightgreen)
![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Debian%20%7C%20Arch%20Linux-lightgrey)

極速瞬開、單檔精簡、跨平台的現代化桌面批次檔案重新命名工具。以 **Rust + Slint** 全面重寫，免去直譯器與單檔自解壓延遲，採用全方角細線網格深色介面、繁體中文優先字型鏈與全向量 SVG 圖示，並支援 Windows、Debian / Ubuntu 與 Arch Linux。

---

## 📦 下載與安裝（GitHub Releases）

前往 [Releases 頁面](https://github.com/marker1111014/renamer/releases) 依系統選擇對應檔案：

- **Windows 10/11 (x86_64)**：下載 `renamer.exe` 直接雙擊執行。
- **Debian / Ubuntu (x86_64)**：下載 `renamer_<version>_amd64.deb` 後執行：
  ```bash
  sudo apt install ./renamer_*_amd64.deb
  ```
- **Arch Linux (x86_64)**：下載 `renamer-<version>-1-x86_64.pkg.tar.zst` 後執行（或使用 [`packaging/arch/PKGBUILD`](packaging/arch/PKGBUILD) `makepkg -si`）：
  ```bash
  sudo pacman -U renamer-*.pkg.tar.zst
  ```
- **通用 Linux (x86_64)**：下載 `renamer-linux-x86_64.tar.gz`（基於 Debian 12 glibc 2.36 建置，解壓即可執行 `./renamer`）。

---

## 🌟 主要功能特色

### 1. ⚡ 極速啟動與現代化雙欄即時預覽
* **原生編譯執行檔**：無需 Python 環境、無需解壓縮暫存檔，雙擊即開。
* **方角極簡深色介面與全向量圖示**：採用 3 階深灰面板、1px 細分割線、底線式模式切換與邊框減噪工具列，全面搭配 SVG 向量圖示與繁體中文優先字型鏈（Windows / Linux 皆不出現缺字方塊）。
* **虛擬化清單 (`ListView`)**：僅渲染可視範圍，同時顯示原始檔名、所屬目錄與目標新檔名，處理大量檔案依然流暢。
* **智慧狀態著色與即時代號**：
  * 🟢 **薄荷綠 (`#34D399`)**：名稱即將變更的檔案。
  * ⚪ **暗灰色 (`#64748B`)**：維持原名或取消勾選（停用）的檔案。
  * 🔴 **亮紅色 (`#F87171`)**：同目錄重複目標檔名衝突，或包含系統禁止字元／保留名稱（`CON`、`NUL`、`COM1`…）之警示。

### 2. 🧩 簡易模式 & 進階可組合管線 (Pipeline)
* **簡易模式**：保留最直覺的「刪除前綴字數 / 全刪」、「前置詞（支援保留空格）」、「起始數字」與「自動補零」。
* **進階管線**：自由啟閉與組合多種批次規則：
  * **修剪字數**：刪除開頭 / 結尾 N 字元或全刪原名（完整支援 UTF-8 中文多字節字元）。
  * **尋找與取代**：支援純文字、區分大小寫與完整正規表達式 (`Regex` + `$1` 捕獲群組)。
  * **流水編號**：可自訂起始數字、步進值、自動補零以及置於開頭或結尾。
  * **前後綴、大小寫與副檔名**：獨立設定前後綴詞、檔名大小寫（全小寫／全大寫／字首大寫）與副檔名轉換／批次取代。

### 3. 🛡️ 零遺失兩階段交易與安全覆蓋防護
* **執行前強阻擋**：不合法檔名與同批目標重複衝突於執行前即強制攔截。
* **原始 ➔ 暫存 ➔ 目標雙階段搬移**：徹底避免檔名互換或循環更名時的互相覆蓋。
* **可逆備份 + 資源回收桶安全覆蓋**：選擇覆蓋既存檔案時，先將舊檔移至可逆暫存路徑；若後續檔案失敗或中途取消，**連同被覆蓋的舊檔一併完整回滾還原**；唯有整批順利完成後才將舊檔移入系統資源回收桶。
* **批次衝突處理**：衝突對話框支援「覆蓋此檔」、「全部覆蓋」、「略過此檔」、「全部略過」與「取消作業」。

### 4. 安全復原 (`Ctrl+Z`) 與背景掃描
* **成功提交式 Undo 堆疊**：僅在復原實際成功後才彈出歷史紀錄，取消或失敗不會遺失復原點。
* **非阻塞背景作業**：資料夾遞迴掃描（支援副檔名篩選與過濾 `.git` / `Thumbs.db` / `desktop.ini` / `.DS_Store`）與大批更名皆於背景執行緒處理，支援隨時中止與視窗關閉保護。
* **跨平台設定整合**：支援命令列傳參啟動（拖放檔案至執行檔或 Linux 桌面啟動器），設定分別儲存於 Windows `%APPDATA%\renamer\settings.json` 與 Linux `~/.config/renamer/settings.json`。

---

## 📂 專案架構

```text
renamer/
├── Cargo.toml                         # Cargo Workspace 與 Release 瘦身設定
├── Cargo.lock                         # 鎖定依賴版本確保建置可重現
├── favicon.ico                        # 應用程式圖示（內嵌至 Windows .exe）
├── packaging/                         # Arch Linux (PKGBUILD) 與 Debian (.deb) 打包腳本
├── .github/workflows/                 # GitHub Actions 跨平台測試與 Release 自動化
└── crates/
    ├── renamer-core/                  # 純核心商務邏輯（零 GUI 依賴）
    │   ├── src/                       # 規則引擎、自然排序、掃描器、兩階段交易與驗證
    │   └── tests/                     # 跨平台核心整合測試 (25 項)
    └── renamer-gui/                   # Slint 桌面前端與跨平台整合
        ├── build.rs                   # Slint 編譯與 Windows 圖示／Manifest 嵌入
        ├── ui/                        # .slint 主題、元件、對話框與向量 SVG 圖示
        ├── src/
        │   ├── config.rs              # 設定與預設集 JSON 持久化
        │   ├── controller.rs          # 無頭可測試 UI 狀態控制器
        │   ├── fonts.rs               # Windows / Linux 繁體中文優先字型與 Fallback 設定
        │   ├── windows_native.rs      # Windows DWM 深色標題列整合
        │   └── main.rs                # 視窗生命週期、拖放接取與背景任務通訊
        └── tests/                     # 控制器與字型覆蓋測試 (5 項)
```

---

## 🚀 開發與建置指令

### 1. 環境需求
* Rust 工具鏈 **1.95** 或以上（含 `rustfmt`、`clippy`）
* Linux 編譯需求：`libfontconfig1-dev pkg-config`（Debian/Ubuntu）或 `fontconfig pkgconf`（Arch Linux）

### 2. 執行靜態檢查與自動化測試
```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

### 3. 本機執行與發行打包
```bash
# 開發模式啟動
cargo run --bin renamer

# 建置瘦身版 Release 執行檔
cargo build --release --bin renamer
```
建置完成後，獨立執行檔位於 `target/release/renamer.exe`（Windows）或 `target/release/renamer`（Linux）。
