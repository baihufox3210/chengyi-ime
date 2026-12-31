# 澄意注音 Windows 版

Windows 11 使用 TSF 輸入法。桌面應用程式透過每使用者的本機 named pipe 連到 `chengyi-ime-daemon.exe`，共用模型、個人詞庫和輸入紀錄。背景程序未啟動或處於 AppContainer／UI-less 模式時，TSF DLL 仍可用唯讀詞庫離線解碼。密碼、PIN 與私人欄位不送入引擎。歷史紀錄加密金鑰由目前 Windows 帳戶的 DPAPI 保護。

## 下載 Windows 11 x64 預覽版

從 [GitHub Release](https://github.com/baihufox3210/chengyi-ime/releases/tag/windows-v1.4.0-preview.1) 下載 ZIP 和 `SHA256SUMS`。用 PowerShell 執行 `Get-FileHash .\chengyi-ime-1.4.0-windows-x64-preview.zip` 並核對 SHA-256。這是未簽署的預覽版。若 Windows 封鎖已核對的 ZIP，可在 ZIP 的內容視窗選擇「解除封鎖」再解壓縮。

之後的預覽版另附單一安裝檔 `chengyi-ime-<版本>-windows-x64-setup.exe`，同樣列在 `SHA256SUMS`。執行後會一次完成全部步驟：安裝 Microsoft Visual C++ 執行階段（x64 與 x86）、複製檔案、註冊兩個 TSF DLL、把「澄意注音」加入目前使用者的鍵盤清單、設定登入時啟動 daemon 並立即啟動。解除安裝可從 Windows 的「已安裝的應用程式」移除。

使用 ZIP 時，先安裝 [Microsoft Visual C++ v14 Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist/) 的 x64 與 x86 版本，然後依下方的安裝步驟執行 `setup.ps1`。

## 建置套件

需要 Visual Studio 2022 或更新版本（C++ 桌面開發與相應架構的 Windows SDK）、CMake 3.21+ 和 Rust stable。語言模型預設使用 CPU，減少顯示驅動及 SDK 依賴。`-Backend Vulkan` 可選用 Vulkan SDK 和 GPU 加速。管理器使用同架構的 Qt 6.5+ MSVC SDK，傳入 `-QtRoot` 時才會編譯且部署 Qt runtime。

```powershell
.\dist\windows\build.ps1 -Architecture x64 -QtRoot C:\Qt\6.8.3\msvc2022_64 -Lexicon C:\data\lexicon.bin -English C:\data\english.txt -Model C:\data\chengyi-di.gguf
```

`-Lexicon` 接受 `ime-cli compile-lexicon` 產生的 `lexicon.bin` 或原始 `lexicon.tsv`。每個使用輸入法的程式都會載入詞庫，`lexicon.bin` 的映射頁面可跨程式共用，正式套件請用它。可用 `-Bigram` 和 `-Unigram` 啟用詞頻表。套件一律附上 `data/plugins` 的表情符號與顏文字外掛。省略完整詞庫時使用內建範例資料。模型放在與程式同層的 `models\model.gguf`，下載或自行安裝的模型可存入 `%LOCALAPPDATA%\chengyi-ime\models`。完整資料的來源和格式見 [資料文件](../../docs/data.md)。

x64 套件同時編譯 x86 DLL，供 32 位元應用程式使用。ARM64 套件從 Visual Studio 的 ARM64 Developer Command Prompt 執行 `-Architecture ARM64`，以 Arm64X 轉送 DLL 讓 ARM64 與 x64 模擬應用程式共用一筆註冊。只需原生 ARM64 時可加 `-NativeArm64Only`。x86、x64 和 ARM64 的 TSF 路徑共用同一個原生 daemon。 [Microsoft Arm64X 建置說明](https://learn.microsoft.com/en-us/windows/arm/arm64x-build)

`-SigningThumbprint` 使用目前使用者憑證存放區中的程式碼簽章憑證和 Windows SDK 的 SignTool。未提供憑證時產出開發套件。正式散布前須簽署並在目標 Windows 版本做安裝測試。 [Microsoft 第三方 IME 規格](https://learn.microsoft.com/en-us/windows/apps/design/input/input-method-editors)

## 安裝與驗證

使用安裝檔時只需執行它，再跳到下方切換輸入法的測試。安裝檔由 `dist\windows\build-installer.ps1 -Stage <套件目錄> -Version <版本> -OutputDir <輸出目錄>` 以 Inno Setup 6 產生。

使用 ZIP 時，解壓縮 ZIP 或使用建置腳本取得套件目錄。在該目錄開啟原生 **64 位元系統管理員 PowerShell** 後執行：

```powershell
Set-ExecutionPolicy -Scope Process RemoteSigned
.\setup.ps1 -Action Install
```

回到一般使用者的 PowerShell 啟動 daemon，並設定登入時啟動：

```powershell
Set-ExecutionPolicy -Scope Process RemoteSigned
& "$env:ProgramW6432\Chengyi IME\setup.ps1" -Action EnableStartup
```

在 Windows 的 **設定 → 時間與語言 → 語言與地區 → 中文（繁體，台灣）→ 語言選項 → 鍵盤** 加入「澄意注音」。重新開啟記事本後按 `Win + Space` 切換。用範例詞庫可以輸入 `su3cl3`，按 `↓` 顯示候選，按 `1` 選字，接著輸入空白與大寫 `OK` 再按 `Enter` 送字。測試時也請確認 `Esc` 取消、切換視窗時候選窗關閉、密碼欄不攔截按鍵，以及停止 daemon 後仍能用唯讀詞庫輸入。

連上背景程序時，`Ctrl+Alt+E` 開啟表情符號、`Ctrl+Alt+K` 開啟顏文字，輸入英文可搜尋。只有已安裝外掛登記的字母會被攔截，其他 `Ctrl+Alt` 快捷鍵與 AltGr 照常交給應用程式。

選字會參考游標前後的文字。終端機、密碼欄與透過 IMM32 相容層輸入的程式不讀取周邊文字。設定檔位於 `%LOCALAPPDATA%\chengyi-ime\config`，可在管理器修改每頁候選數和「參考後方文字」。管理器在 Windows 不提供線上更新，請下載新的安裝檔。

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

這兩項測試會檢查 DLL 載入、COM 類別工廠，以及 C++ 呼叫 Rust 時的組字、選字、UTF-16 游標和送字結果。Windows CI 也會在 MSVC 建置後執行。語言設定檔註冊、`Win + Space` 切換和記事本內的組字與候選窗，需要在 Windows 11 實機或虛擬機實測。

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

## 移除

先從 Windows 語言選項移除澄意注音，關閉使用它的應用程式。在一般使用者的 PowerShell 執行 `setup.ps1 -Action DisableStartup`，再以系統管理員身分執行 `setup.ps1 -Action Unregister`。關閉 daemon 後即可刪除安裝目錄。個人資料位於 `%LOCALAPPDATA%\chengyi-ime`，取消註冊時會保留。
