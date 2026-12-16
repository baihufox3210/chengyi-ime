# 澄意注音 Windows 原型

支援 Windows 11 x64 桌面應用程式。Windows 透過 Text Services Framework（TSF）載入 DLL，DLL 直接使用 Rust 解碼引擎與唯讀詞庫。原型包含大千鍵位、中英混輸、游標編輯、鍵盤選字與送字。模型、個人詞庫、輸入紀錄、Qt 管理器、UI-less 模式，以及 x86／ARM64 應用程式支援留待後續。

## 建置與註冊

需要 Visual Studio 2022 的「使用 C++ 的桌面開發」工作負載、Windows SDK、CMake 3.21+ 與 Rust stable。在 PowerShell 的專案根目錄執行：

```powershell
rustup target add x86_64-pc-windows-msvc
cmake -S shells/windows-tsf -B build/windows-tsf -G "Visual Studio 17 2022" -A x64
cmake --build build/windows-tsf --config Release
```

預設使用內建的範例詞庫。若要使用完整詞庫，在 CMake 設定時加上 `-DCHENGYI_LEXICON=<中文 TSV 的路徑>` 和 `-DCHENGYI_ENGLISH=<英文字表的路徑>`。安裝時會把兩個檔案複製到 DLL 旁，分別命名為 `lexicon.tsv` 和 `english.txt`。資料來源與格式見 [資料文件](../../docs/data.md)。

在 **64 位元、以系統管理員身分執行的 PowerShell** 安裝及註冊：

```powershell
$imeDir = Join-Path $env:ProgramFiles 'Chengyi IME'
cmake --install build/windows-tsf --config Release --prefix "$imeDir"
& "$env:SystemRoot\System32\regsvr32.exe" "$imeDir\chengyi-tsf.dll"
```

在 Windows **設定 → 時間與語言 → 語言與地區 → 中文（繁體，台灣）→ 語言選項 → 鍵盤** 加入「澄意注音」。如果語言清單沒有「中文（繁體，台灣）」，先新增該語言。重新開啟測試程式，再按 `Win + Space` 切換到澄意注音。

在記事本測試 `su3cl3` 是否出現「你好」。按 `↓` 打開候選清單，按 `1` 選字，輸入空白與大寫 `OK`，再按 `Enter` 送字。另可測試 `Esc` 取消組字，以及在兩個視窗之間切換時清除候選視窗。

這個開發建置未簽署。受控環境可能會阻擋它。正式散布前須簽署 DLL，並在目標 Windows 版本驗證安裝與輸入。見 [Microsoft 第三方 IME 規格](https://learn.microsoft.com/en-us/windows/apps/design/input/input-method-editors)。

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

## 移除

先從語言選項移除澄意注音、關閉使用過它的應用程式，再以系統管理員身分執行：

```powershell
$imeDir = Join-Path $env:ProgramFiles 'Chengyi IME'
& "$env:SystemRoot\System32\regsvr32.exe" /u "$imeDir\chengyi-tsf.dll"
```

取消註冊成功後即可刪除安裝目錄。若 DLL 仍被佔用，登出再登入後重試。
