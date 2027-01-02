# 語言模型基準

用 `ime-predictor` 正式的 `Predictor` 路徑（含切換與幽靈文字門檻）測兩件事：候選重排與幽靈文字續寫。

```sh
eval/lm/run.sh chengyi-lan ~/.local/share/chengyi-ime/models/chengyi-lan-Q4_K_M.gguf
```

結果寫進 `eval/lm/results/`（已 gitignore）。裝了 `llama-perplexity` 會順便算留存集困惑度。

| 檔案 | 內容 |
|---|---|
| `rerank.txt` | 候選重排 100 題：`編號 ## 類別 ## 前文 ## 候選1\|候選2… ## 正解索引`，候選1 是輸入法預設第一名 |
| `ghost.txt` | 幽靈文字 100 題：`編號 ## 類別 ## 前文 ## 參考續寫` |
| `heldout.txt` | 留存語料 35 段，只用來算困惑度，不與上面重疊 |

## 指標

| 項目 | 指標 |
|---|---|
| 候選重排 | 原始 argmax 準確率（不套門檻）、正式路徑準確率、誤切換率（越低越好）、正確修正率 |
| 幽靈文字 | 覆蓋率、首字吻合、前 2 字吻合（門檻 min_prob 0.5，最多 8 字） |
| 困惑度 | `llama-perplexity -c 128`，越低越好 |

<details>
<summary><b>正式路徑怎麼算</b></summary>

<br>

題目沒有解碼器成本，所以模型分數要比預設第一名高出 `switch_margin`（3.0 nats）才切換。輸入法實際執行時，有解碼器成本的候選依模型對數機率、相對解碼成本與切換門檻合併評分。

</details>

## 限制

- 題目與留存語料都是作者寫的台灣繁體書面語，和 chengyi 模型的訓練語料風格相近，會偏袒微調模型。
- 幽靈文字只有一個參考續寫，前 2 字吻合率是下限。
- 候選重排的正解是人工判斷，未經母語者逐題校對。

要比較模型、看真實打字的表現，用 [`eval/bench`](../bench/README.md)。

## 游標右文實驗

管理程式「設定」頁的「參考後方文字」可切換關閉、快速（最多 2 字）或完整（預設，最多 8 字），也可在 `~/.config/chengyi-ime/config` 設定 `right_context = off`、`fast` 或 `full`。設定檔沒有此項時才讀取舊環境變數 `IME_RIGHT_CONTEXT`。Fcitx 5 只在快照有效、沒有選取文字且通過隱私檢查時把右文送至本機服務。右文只參與候選和逐詞驗證的模型評分，不會接到輸出、輸入歷史或續寫提示。句尾沒有右文時仍使用原流程。

`right.tsv` 是 8 組人工對照題。每組保持按鍵、前文相同，改變右文和正解。下列指令比較實際引擎輸出，需先設定詞庫與 `IME_LLAMA_MODEL`。未全對時評測會回傳 1。

```sh
cargo build --release -p ime-cli --features llama
left=$(mktemp)
cut -f1-3 eval/lm/right.tsv > "$left"
target/release/ime-cli eval --llm "$left"
target/release/ime-cli eval --llm --right eval/lm/right.tsv
rm "$left"
```

CLI 評測獨立於桌面設定。測快速模式時先將第四欄截到兩個 Unicode 字元。使用 `--right` 時第四欄是右文，第五欄開始才是其他可接受寫法。既有評測檔維持原格式。人工題專門測試上下文消歧，不能推估日常輸入的命中率。

若有兩欄的大千注音語料，可用 `python3 eval/lm/middle.py cases.tsv > middle.tsv` 產生句中插入案例，再用上述流程比較。工具取至少六字的句子，假設每字一音，以聲調鍵或空白切音，略過音節數與字數不符或鍵序未完整結束的句子。中間兩個字作為輸入目標，其餘文字模擬游標兩側的編輯器內容。切點可能落在詞中，這是合成的編輯任務。

## 同音候選的前後文測試

沿用發行版的模型、詞庫、詞頻與詞對，使用預設融合參數。

```sh
target/release/ime-cli eval --llm eval/lm/context-pairs.tsv
target/release/ime-cli eval --llm --right eval/lm/cursor-pairs.tsv
```

第一組涵蓋整句、分段輸入和前一句重複用詞。第二組固定游標兩側的文字，測試只補一部分時的候選排序。短語可能有多種合理解讀，期望欄記錄這組測試要表達的意思。

## 後續輸入改變分詞

`selection.tsv` 測試連打與已送出前文的情況，涵蓋「只到明天／指導老師」、「在處理／再處理一次」及「將註釋改成中文／他將注視著我」。`selection-cursor.tsv` 把部分線索放在游標右邊，只比對輸入法應補入的文字。

沿用上面的詞庫與模型設定。省略 `--llm` 可測解碼器。加上 `--paced` 會在每次按鍵後等候模型回應，用來檢查較早的選字是否妨礙後續分詞。

```sh
target/release/ime-cli eval --llm eval/lm/selection.tsv
target/release/ime-cli eval --llm --paced eval/lm/selection.tsv
target/release/ime-cli eval --llm --right eval/lm/selection-cursor.tsv
target/release/ime-cli eval --llm --paced --right eval/lm/selection-cursor.tsv
```

## 逐鍵候選追蹤

沿用評測的詞庫、詞頻、詞對與 GGUF 模型設定。從評測檔取出要重打的一行，保留按鍵欄中的空格。

```sh
rg -F '到回收廠見嗎' eval/lm/selection.tsv > /tmp/ime-trace.tsv
target/release/ime-cli trace /tmp/ime-trace.tsv
target/release/ime-cli trace --burst /tmp/ime-trace.tsv
target/release/ime-cli trace --right eval/lm/selection-cursor.tsv
```

`trace` 預設每鍵等模型完成，並列出同一鍵發起的所有後續修正輪次。`--burst` 在最後一鍵才評分，對應 `eval --llm`。`--right` 採用 `eval --right` 的欄位順序。混合中英文輸入仍會印出實際結果，期望前綴只比對可對齊的漢字。

- 期望前綴候選的編號從 1 開始，對應同一輪列出的候選。清單沒有期望前綴時，先查候選產生。
- 有期望前綴時，對照解碼成本、整句評分、語境淨分、首輪選擇和最終提案。語境淨分已扣除解碼成本和切換門檻，會在首輪參與比較。正值支持候選，負值支持保留原候選。評分欄為「—」時，該輪沒有可用分數。分數來自同一次執行，用於同一輪內的比較。
- 看「套用後」確認引擎實際保留哪些文字。後續輪次可能只採納提案的一部分，也可能重新評估較早的選字。

輸出包含輸入文字及游標前後文，只以提供的 TSV 重打。即使最終文字與期望不同，`trace` 也會完整輸出診斷結果。需要準確率和失敗結束碼時，使用 `eval`。

## 分詞與後文挑戰集

`continuation.tsv` 收錄 216 組連續輸入，保留目前仍會選錯的例子。前 131 組用來檢查分詞、字形與常用短語，後 85 組加入不同地點、受詞和日常句子。測試逐字比對，連「台北」和「臺北」也會算成不同結果。這些例子用於開發比較，不能代表日常輸入的準確率。

使用相同的詞庫、詞頻、詞對與 GGUF 模型，比較修改前後的每一題。只要有一題不符，指令就會回傳 1。

```sh
target/release/ime-cli eval --llm eval/lm/continuation.tsv
```

遇到開頭有兩種分詞的短句，例如「只是｜用」和「只｜適用」，先看候選清單中有沒有兩種分法，再看重排結果。引擎會在一次批次評分中比較開頭及接上後文的分數。若後文明顯支持另一個分法，便能調整原本偏好常見開頭的結果。遇到多個競爭者同時達到門檻，保留第一輪的選擇。已手選的文字和使用者自訂詞仍受保護。
