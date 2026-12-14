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

題目沒有解碼器成本，所以模型分數要比預設第一名高出 `switch_margin`（4.0 nats）才切換。輸入法實際執行時有解碼器成本，改用對數線性融合：候選分數 = 模型 log 機率 − 0.75 ×（解碼成本 − 第一名成本）− 2.0，取最高分。

</details>

## 限制

- 題目與留存語料都是作者寫的台灣繁體書面語，和 chengyi 模型的訓練語料風格相近，會偏袒微調模型。
- 幽靈文字只有一個參考續寫，前 2 字吻合率是下限。
- 候選重排的正解是人工判斷，未經母語者逐題校對。

要比較模型、看真實打字的表現，用 [`eval/bench`](../bench/README.md)。
