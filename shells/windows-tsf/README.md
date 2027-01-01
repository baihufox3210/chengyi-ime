# 澄意注音 Windows 版

Windows 11 使用 TSF 輸入法。桌面應用程式透過每使用者的本機 named pipe 連到 `chengyi-ime-daemon.exe`，共用模型、個人詞庫和輸入紀錄。背景程序未啟動或處於 AppContainer／UI-less 模式時，TSF DLL 仍可用唯讀詞庫和符號盤離線輸入。組字途中背景程序中斷時，會在離線模式接著組字。市集應用程式等 AppContainer 不會連到背景程序，避免它們讀取個人詞庫。密碼、PIN 與私人欄位不送入引擎。歷史紀錄加密金鑰由目前 Windows 帳戶的 DPAPI 保護。

## 安裝與更新

從 [GitHub Releases](https://github.com/baihufox3210/chengyi-ime/releases/latest) 最新正式版下載 `chengyi-ime-windows-x64-setup.exe` 並執行。它會一次完成全部步驟：安裝 Microsoft Visual C++ 執行階段（x64 與 x86）、複製檔案、註冊兩個 TSF DLL、把「澄意注音」加入目前使用者的鍵盤清單、設定登入時啟動 daemon 並立即啟動。可以用 `Get-FileHash` 和同一頁的 `SHA256SUMS` 核對。

重新執行安裝檔可修復鍵盤註冊與啟動設定。按管理器側邊欄的「檢查更新」，有新版時按「更新」。它會下載最新正式版的安裝檔、核對 SHA-256，在系統授權後安裝，再重新開啟管理器。更新時不必關閉其他程式或重新開機，使用中的舊檔會改名並在下次開機時刪除。已經開啟的程式要重新開啟，才會載入新版輸入法。電腦上有其他人登入時，安裝檔會用工作排程器以各人自己的一般權限，重新啟動他們原本執行中的 daemon。

解除安裝可從 Windows 的「已安裝的應用程式」移除。個人資料位於 `%LOCALAPPDATA%\chengyi-ime`，解除安裝時會保留。鍵盤清單會從所有已登入的使用者移除「澄意注音」，即使是用另一個系統管理員帳戶解除安裝。當時沒有登入的使用者，Windows 不會載入他們的設定，若清單裡還留著，要自己在語言選項移除。

## 建置套件

需要 Visual Studio 2022 或更新版本（C++ 桌面開發與相應架構的 Windows SDK）、CMake 3.21+ 和 Rust stable。語言模型預設使用 CPU，減少顯示驅動及 SDK 依賴。x64 套件附有多個 `ggml-cpu-*.dll`，daemon 啟動模型時依處理器選用 AVX2、AVX-512 等版本，舊處理器也能執行。`-Backend Vulkan` 可選用 Vulkan SDK 和 GPU 加速。管理器使用同架構的 Qt 6.5+ MSVC SDK，傳入 `-QtRoot` 時才會編譯且部署 Qt runtime。

```powershell
.\dist\windows\build.ps1 -Architecture x64 -QtRoot C:\Qt\6.8.3\msvc2022_64 -Lexicon C:\data\lexicon.bin -English C:\data\english.txt -Model C:\data\chengyi-di.gguf
```

`-Lexicon` 接受 `ime-cli compile-lexicon` 產生的 `lexicon.bin` 或原始 `lexicon.tsv`。使用輸入法的程式只在連不到 daemon 時載入詞庫。`lexicon.bin` 的映射頁面可跨程式共用，正式套件請用它。可用 `-Bigram` 和 `-Unigram` 啟用詞頻表。套件一律附上 `data/plugins` 的表情符號與顏文字外掛。省略完整詞庫時使用內建範例資料。模型放在與程式同層的 `models\model.gguf`，下載或自行安裝的模型可存入 `%LOCALAPPDATA%\chengyi-ime\models`。完整資料的來源和格式見 [資料文件](../../docs/data.md)。

x64 套件同時編譯 x86 DLL，供 32 位元應用程式使用。ARM64 套件從 Visual Studio 的 ARM64 Developer Command Prompt 執行 `-Architecture ARM64`，以 Arm64X 轉送 DLL 讓 ARM64 與 x64 模擬應用程式共用一筆註冊。只需原生 ARM64 時可加 `-NativeArm64Only`。x86、x64 和 ARM64 的 TSF 路徑共用同一個原生 daemon。 [Microsoft Arm64X 建置說明](https://learn.microsoft.com/en-us/windows/arm/arm64x-build)

`-SigningThumbprint` 使用目前使用者憑證存放區中的程式碼簽章憑證和 Windows SDK 的 SignTool。未提供憑證時產出開發套件。正式散布前須簽署並在目標 Windows 版本做安裝測試。 [Microsoft 第三方 IME 規格](https://learn.microsoft.com/en-us/windows/apps/design/input/input-method-editors)

### 產生安裝檔

`build.ps1` 會輸出套件目錄，再交給 Inno Setup 6：

```powershell
.\dist\windows\build-installer.ps1 -Stage <套件目錄> -Version <版本> -OutputDir <輸出目錄>
```

ARM64 套件加上 `-Architecture ARM64`。

## 驗證

在 Windows 的 **設定 → 時間與語言 → 語言與地區 → 中文（繁體，台灣）→ 語言選項 → 鍵盤** 確認已有「澄意注音」，沒有就手動加入。重新開啟記事本後按 `Win + Space` 切換。用範例詞庫可以輸入 `su3cl3`，按 `↓` 顯示候選，按 `1` 選字，接著輸入空白與大寫 `OK` 再按 `Enter` 送字。測試時也請確認 `Esc` 取消、切換視窗時候選窗關閉、密碼欄不攔截按鍵，以及停止 daemon 後仍能用唯讀詞庫輸入。

`Ctrl+Alt+E` 開啟表情符號、`Ctrl+Alt+K` 開啟顏文字，輸入英文可搜尋。候選字、符號和翻頁按鈕都可以用滑鼠點選。只有已安裝外掛登記的字母會被攔截，其他 `Ctrl+Alt` 快捷鍵與 AltGr 照常交給應用程式。

選字會參考游標前後的文字。終端機、密碼欄與透過 IMM32 相容層輸入的程式不讀取周邊文字。設定檔位於 `%LOCALAPPDATA%\chengyi-ime\config`，可在管理器修改每頁候選數和「參考後方文字」。儲存後從下一次組字開始生效。

有打包 Qt 管理器時，可從安裝目錄啟動 `chengyi-ime-manager.exe`，調整模型或個人詞庫。背景程序預設會在模型閒置後釋放記憶體，桌面按鍵回應走有逾時的 pipe，預測執行緒的優先級低於打字流程。

## 在 Linux 測試

純 Rust 的引擎和前端測試可以直接在 Linux 執行：

```sh
cargo test --locked -p ime-core -p ime-windows-frontend
```

安裝 MinGW-w64 x64、CMake、Ninja 和 Wine 後，可以交叉編譯 DLL，並用 Wine 跑同一組 Windows 測試程式：

```sh
rustup target add x86_64-pc-windows-gnu
cmake -S shells/windows-tsf -B build/windows-tsf-wine -G Ninja \
  -DCMAKE_SYSTEM_NAME=Windows \
  -DCMAKE_CXX_COMPILER=x86_64-w64-mingw32-g++ \
  -DCMAKE_CROSSCOMPILING_EMULATOR=wine
cmake --build build/windows-tsf-wine
wine_test_prefix="$(mktemp -d)"
WINEPREFIX="$wine_test_prefix" ctest --test-dir build/windows-tsf-wine --output-on-failure
```

這些測試會檢查 DLL 載入、COM 類別工廠、C++ 呼叫 Rust 時的組字、選字、UTF-16 游標和送字結果，以及候選窗的滑鼠操作。執行 `chengyi-tsf-popup-test capture` 可把候選窗和提示存成點陣圖檢查外觀。Windows CI 也會在 MSVC 建置後執行。語言設定檔註冊、`Win + Space` 切換和記事本內的組字與候選窗，需要在 Windows 11 實機或虛擬機實測。

### Linux 上的 Clangd 診斷

在專案根目錄用 MinGW-w64 產生編譯資料庫。這一步只需要設定 CMake。TSF 目錄的 `.clangd` 指向 `build`，Clangd 會從裡面的 `compile_commands.json` 讀取 Windows 目標、C++20 與專案的巨集設定。

```sh
cmake -S shells/windows-tsf -B shells/windows-tsf/build -G Ninja \
  -DCMAKE_SYSTEM_NAME=Windows \
  -DCMAKE_CXX_COMPILER=x86_64-w64-mingw32-g++ \
  -DCMAKE_EXPORT_COMPILE_COMMANDS=ON
```

設定完成後重新啟動編輯器的 Clangd。若 Clangd 仍找不到 MinGW 的系統標頭，在 Clangd 啟動參數加入 `--query-driver=/usr/bin/x86_64-w64-mingw32-g++`。如果 MinGW 安裝在別處，使用編譯資料庫裡的編譯器絕對路徑。


若要在 Linux 交叉編譯帶 CPU 模型的 MinGW daemon，使用一個新的 Cargo 目標目錄，並指定 ggml 的 Windows 靜態函式庫前綴修正。

```sh
CARGO_TARGET_DIR="$PWD/build/windows-gnu-model" \
CMAKE_PROJECT_ggml_INCLUDE="$PWD/shells/cmake/MinGWGgml.cmake" \
  cargo build --locked --release --target x86_64-pc-windows-gnu -p ime-daemon --features llama
```

### 發布與驗證

推送對應套件版本的 `vX.Y.Z` 標籤會建立草稿。Windows 安裝測試、Arch Linux 建置和共用測試通過後，發布流程會合併兩份校驗碼，並核對 GitHub 儲存的三個檔案。手動執行建置只產生測試用檔案。

若要為安裝程式加入 Authenticode 簽章，請在 GitHub Actions secrets 設定 `WINDOWS_SIGN_PFX_BASE64`（含私鑰的程式碼簽署 PFX，以 Base64 編碼）與 `WINDOWS_SIGN_PASSWORD`。沒有設定憑證時產生未簽署的安裝程式。設定後會在計算校驗碼前驗證簽章與時間戳記。安裝時若出現錯誤碼 20，代表鍵盤或背景服務未能就緒，請用一般使用者身分重新執行安裝程式，讓安裝程式自行要求管理員授權。
