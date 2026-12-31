# 首輪模型重排校準

準備兩份 `ime-cli eval` 格式的 TSV，內容為按鍵、期望文字、選填前文及其他可接受寫法。按鍵相同的案例應放在同一份。請在比較模型前固定保留集。只需產生校準設定時可省略 `--heldout`。

```sh
cargo build --release -p ime-cli --features llama
IME_LLAMA_MODEL=/path/to/model.gguf python3 -I eval/bench/calibrate.py \
  --train train.tsv --heldout heldout.tsv
python3 -m unittest discover -s eval/bench -p test_calibrate.py
```

先設定 `IME_LEXICON`、`IME_ENGLISH`、`IME_BIGRAM` 與 `IME_UNIGRAM`，以重現目標輸入法的候選。工具透過 `ime-cli jobs --llm` 擷取模型分數與解碼成本，各自減去第一候選的分數與成本得到 ΔLM 與 Δcost。`null` 模型分數代表無有效分數，缺解碼成本則沿用 `IME_SWITCH_MARGIN` 的規則比較成本融合基準。

- **成本融合校準**在訓練集搜尋 `IME_COST_WEIGHT` 和 `IME_SWITCH_BIAS`。另以相同按鍵分組做至多五折交叉驗證，每折只用其他組選權重。若只有一組按鍵，沿用基準參數。輸出的設定可用 `ime-cli eval --llm` 重跑整句。
- **機率校準**使用 ΔLM、Δcost，以及該候選相對其他候選最高模型分數的差，擬合 L2 正則化 logistic。訓練資料依按鍵分組，固定分成最多五折。同組案例只出現在同一折，每句由未曾讀過該組的模型提名機率最高的替代候選。用這些逐折預測在間隔 0.025 的固定網格選門檻，再以完整訓練集擬合輸出的權重。
- 兩種校準都最大化「修正數 − 誤改數 × 代價」，`--harm-cost` 預設為 2。報告分開列出用於選門檻的逐折結果、完整訓練集結果，以及選填的保留集結果。Brier 分數越小越好，對照基準用訓練集可校準替代候選的正解比例預測每個候選。

可透過 `--train-jobs` 和 `--heldout-jobs` 重用原始 `jobs --llm` JSONL，重試時可省下模型推論。快取須包含第一行設定，並按照對應 TSV 中案例的順序，以相同按鍵、前文、字庫、模型及融合參數擷取。

模擬以首輪候選整段替換計分。將校準報告的 `IME_CALIBRATION` 值帶入完整轉換，可量測逐詞檢查與後續重排後的整句正確率。

```sh
IME_CALIBRATION="${profile}" target/release/ime-cli eval --llm heldout.tsv
```

設定值依序為機率門檻、截距、ΔLM 權重、Δcost 權重與模型分差權重，以逗號分隔。門檻 1 會保留成本完整輪次的第一候選。同輪只要任何候選缺成本（例如混打的英文候選），工具與 CLI 都整輪沿用原本的融合規則。這些輪次不納入機率訓練或 Brier 分數。校準只由 CLI 環境變數啟用。
