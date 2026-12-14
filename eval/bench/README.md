# 模型橫評

每個 GGUF 模型跑同一套固定題目，結果寫進 `eval/bench/results/<名稱>/`（已 gitignore），再用 `compare.py` 做配對檢定。

```sh
eval/bench/run.sh chengyi-di ~/.local/share/chengyi-ime/models/chengyi-di-Q4_K_M.gguf
eval/bench/run.sh chengyi-lan ~/.local/share/chengyi-ime/models/chengyi-lan-Q4_K_M.gguf
python3 -I eval/bench/compare.py chengyi-di chengyi-lan
```

需要完整詞庫（`IME_LEXICON`，預設 `/usr/share/chengyi-ime/lexicon.tsv`）。第三個參數是輸入紀錄的句數，預設 1500，`0` 表示不用輸入紀錄。

## 指標

| 指標 | 資料 | 說明 |
|---|---|---|
| 每字位元數 | 留存語料、輸入紀錄 | 總負對數機率 ÷ 字數，不受詞表影響，可跨模型比較 |
| 同音詞判別 | 留存語料、輸入紀錄 | 把詞換成同讀音的詞（詞庫前 3 名），看模型能否把原詞排第一。不套門檻，附 Wilson 95% 區間、MRR、平均分差 |
| 整句重打 | 輸入紀錄 | `ime-cli replay --llm --first N`，完整引擎加模型，逐句比對錯 |
| 幽靈文字 | 輸入紀錄 | `ime-cli ghost-replay --no-phrases --first N`，報告顯示率、整段正確率、省字率、淨省鍵率等 |
| 候選重排、幽靈文字 | [`eval/lm`](../lm/README.md) | 作者自撰題目，偏袒微調模型，只當參考 |

輸入紀錄是你自己的真實打字，晚於所有模型的訓練截止，最可信。腳本只輸出統計數字與逐題 1／0，不輸出任何文字。`--first N` 固定範圍，避免背景持續寫入讓兩次執行的句子不同。

<details>
<summary><b>幽靈文字怎麼重打</b></summary>

<br>

每句從第 1 字起，用正確的前文與已打部分詢問。和輸入法一樣先查常用片語（只用該句之前的紀錄建立，避免看到答案），沒有才走正式的 `Predictor` 路徑。提示完全吻合就當作按右鍵整段接受；只有前幾個詞吻合就按 Shift+右鍵逐詞接受到最後一個吻合的詞界；都不吻合就前進一字。

片語與模型分開報告顯示率、整段正確率（附 Wilson 區間）、逐詞可用率、首字正確率與每百字無用提示；合計報告省字率與淨省鍵率（大千按鍵數扣掉接受用的右鍵）。`IME_GHOST_MIN_PROB` 可覆寫模型門檻來掃描。橫評只看模型，用逐句淨省鍵數做配對符號檢定。

</details>

## 讀結果

- 一定要看 `compare.py` 的 p 值。差幾個百分點、n 只有幾百時通常不顯著。
- 同音詞題目有無解的情形（他／她、在／再），上限低於 100%，但對每個模型都一樣。
- 留存語料只有 35 段且由作者撰寫；輸入紀錄才接近實際使用。
- 詞表不同時逐句 nats 的差沒有意義，請比每字位元數。
- 幽靈文字的已打部分是正確答案，不是引擎實際轉出的字，所以測的是續寫本身。輸入紀錄只存中文詞、不含標點，片段平均不到 5 字，片段後的續寫不計，省字率因此偏低。常用片語表每句重建，比 daemon 定期重建的新一點，結果略為樂觀。
