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

管理程式「設定」頁的「參考後方文字」可切換關閉、快速（預設，最多 2 字）或完整（最多 8 字），也可在 `~/.config/chengyi-ime/config` 設定 `right_context = off`、`fast` 或 `full`。設定檔沒有此項時才讀取舊環境變數 `IME_RIGHT_CONTEXT`。Fcitx 5 只在快照有效、沒有選取文字且通過隱私檢查時把右文送至本機服務。右文只參與候選和逐詞驗證的模型評分，不會接到輸出、輸入歷史或續寫提示。句尾沒有右文時仍使用原流程。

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
