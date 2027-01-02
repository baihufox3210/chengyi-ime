# Changelog

## Unreleased

## 2.0.0 — 2027-01-02

- Promote the RC input engine to stable with improved cursor context, typo recovery and local learning.
- Test Windows upgrades, downgrades and re-upgrades with encrypted activity and custom dictionary entries before publication.

## 2.0.0-rc.3 — 2027-01-02

- Choose a single character from the words on both sides, for example 請幫我搬這張桌子, 幫我們倒茶 and 蠟燭被風吹熄了.
- Write 再 after a finished action and before a degree, as in 吃完藥再睡覺 and 再晚一點, and keep 在 before places, as in 掛在高一點的地方.
- Recognize adverbial 地 from both neighbors, adjectives after degree adverbs (刀很利), and a short subject before adverbs (雨一直在下).

## 2.0.0-rc.2 — 2027-01-02

- Relate a subject to its predicate across adverbs, for example 電話一直在響 and 公車只載到火車站.
- Stop treating the cursor as the end of a sentence when text follows it. Alternatives such as 再 and 載 now reach the language model.

## 2.0.0-rc.1 — 2027-01-02

- Use preceding subjects and negation to distinguish ongoing actions from repetitions after a partial commit.
- Use both sides of the cursor for compounds, objects and destinations.
- Allow a new word to receive typo correction after a previous repair was undone.
- Offer a stable Windows release to an installed preview of the same version.

## 2.0.0-alpha.3 — 2027-01-02

- Improve cursor choices for transport, timing and repeated actions, including 載, 在 and 再.
- With typo fixing on, consider a wider set of matches for an entire word when no stronger repair exists.
- Keep independent typo repairs in the same composition and undo the most recent one with Backspace.

## 2.0.0-alpha.2 — 2027-01-02

- With `typo_fixing` on, recover a valid but mistyped syllable in a three- or four-syllable word. Backspace restores the original input.
- Keep reviewed text stable when the preedit slides during an unfinished syllable. Reconsider it when the next tone arrives.
- Learn the character before or after a manually selected two-character word from repeated corrections. Forgetting learned words removes this context.

## 2.0.0-alpha.1 — 2027-01-02

- Use up to eight characters after the cursor by default. Existing fast and off settings still apply. The candidate menu uses this context for alternatives while keeping the first shortcut stable.
- Require stronger evidence before the language model changes the start of a phrase with limited context or rewrites multiple characters across a word boundary.
- Learn recurring pairs from corrected phrases when one of the characters has been explicitly chosen. This uses the existing local history and respects its retention and deletion settings.

## 1.16.11 — 2027-01-02

- Write 然後我在看書 instead of 然後我再看書, and choose 在 for 我在 followed by a verb leading up to 的時候, as in 我在打字的時候.

## 1.16.10 — 2027-01-02

- Count a character's uses inside words when ordering single characters in the candidate window. The first candidate stays the same.

## 1.16.9 — 2027-01-02

- Keep a long dictionary word from losing its last character to a neighbouring word, so 資料夾是的 is no longer written as 資料夾式的.

## 1.16.8 — 2027-01-02

- Reduce more corrections that change back while typing, such as in 只適用這種方法. Text already before the cursor is no longer rescored, so inserting 在改的同時 no longer jumps to 再改 on the way.

## 1.16.7 — 2027-01-02

- Use the host CPU features by default for local x86-64 Linux GNU builds. Local Arch packages now include both daemons, just like release packages. Check the full x86-64-v3 feature set before switching to the faster daemon.
- Keep overlapping context windows from double-counting evidence against a candidate. This fixes 到回收廠見嗎 on AVX2 builds.

## 1.16.6 — 2027-01-02

- Reduce repeated corrections as new words take shape, including 只到明天 and 只住一天. Reuse model scores when a later pass compares the same text in reverse order.
- Add per-key timing for the input engine and background prediction to the CLI. See the benchmark guide in `eval/bench/README.md`.
- Keep reviewed characters steady while the next Zhuyin syllable is incomplete. For example, 只 stays on screen as you type the first key of 適 in 只適合. The completed syllable can still change word boundaries.
- Keep the same candidate list when an earlier automatic correction is still on screen. This fixes cases where slowing down changed the final text.
- Choose 再 in 週末再測試 and 在 in 你在改的同時 and 你在說的同時.

## 1.16.5 — 2027-01-02

- Write 開新分支 instead of 開心分支, and 也要加, 加了嗎 and 道個歉 instead of 也要家, 家了嗎 and 到個歉.
- Choose 在 or 再 after 沒, 沒有 and 有沒有 by whether the action is ongoing rather than from a list of verbs, so 我沒在追劇 takes 在 and 他沒再出現 takes 再.

## 1.16.4 — 2027-01-01

- Read 在 as "in the middle of" after 沒, 沒有 and 有沒有, so 沒在用 and 有沒有在聽 no longer become 沒再用 and 有沒有再聽. With a count or experience, such as 沒再用過, it stays 再.
- Write 幫我做一下 instead of 幫我坐一下, and 請坐一下 instead of 請做一下.

## 1.16.3 — 2027-01-01

- Stop adding a space at the end of converted text. Some programs report letters after the cursor that are not on screen, which left a stray space after Chinese sentences. Spaces between Chinese and English inside the text are unchanged. When inserting Chinese right before existing English, type the space yourself.

## 1.16.2 — 2027-01-01

- Stop the language model from switching a character to one that seldom has the typed reading, so 噁不噁心 no longer becomes 我不噁心. The model judges only the text, not how it is pronounced. Such characters can still be picked from the candidate list, and words, your own entries and nearby-key correction work as before.

## 1.16.1 — 2027-01-01

- Fix the blurry input method icon in Linux trays and switch popups. Small sizes are now drawn from the SVG instead of scaled from a smaller bitmap. If the icon is blank right after upgrading, restart the panel or log in again.

## 1.16.0 — 2027-01-01

- Fix the release check for builds without language model support.
- Preserve the dictionary preference for single-syllable insertions while using right context to resolve competing word boundaries.
- Add `ime-cli trace` to show candidates, scores, and the text applied after each key, including follow-up rounds and context on either side of the cursor.
- Include local context evidence in the first candidate ranking, so phrases such as 到回收廠見嗎 can select the intended homophone immediately. Keep context-confirmed text stable in follow-up rounds.

## 1.15.16 — 2027-01-01

- Compare nearby and full-clause context when choosing homophones, so phrases such as 到回收廠見嗎 and 要在不調整 can select the intended characters.
- Use text after the cursor in the dictionary decoder, so an existing 的 helps select 成適合 in 選成適合的.
- Keep surrounding spellings stable when applying a model correction. Reconsider word boundaries when new input can change them.

## 1.15.15 — 2027-01-01

- Use the words that follow, including text after the cursor, to tell apart homophones and word boundaries, as in 只到明天 and 指導老師, or 在處理 and 再處理一次.
- Let the on-device language model compare competing word boundaries by how the sentence continues. The model is unchanged, and text you picked yourself or added to your dictionary stays.
- Add grammar rules for phrases with 只 and similar words that the model cannot separate, such as 只試了一次就.

## 1.15.14 — 2027-01-01

- Weigh earlier automatic corrections again as you keep typing. A correction made when only 只 was typed could hold on to the wrong word, turning 只適合 into 只是和 and 只到 into 指導 depending on how fast you typed. Typing speed now rarely changes the result. The language model is unchanged.
- Let an automatic correction settle the character without deciding where the word ends, so the following syllables can still form a different word before the model answers.

## 1.15.13 — 2027-01-01

- Put a space between Chinese and English letters or digits, so 我用GitHub寫 becomes 我用 GitHub 寫. Text already in the editor counts only when the program reports it. Set `auto_space = off` to turn this off.
- Write known names the usual way when typed in lowercase, such as `sitcon` as SITCON, `iphone` as iPhone and `github` as GitHub. Addresses, paths and options keep their spelling, as does a terminal line without Chinese. The typed form stays in the candidate list. Set `auto_casing = off` to turn this off.
- Read a known name that is also Zhuyin, such as `ai` or `ui`, as English after a space or an English word.
- Without a space, the language model decides whether such a syllable is the name, so 我用ai becomes 我用 AI while 撫摸 stays. Backspace takes it back.
- Turn automatic spacing, name capitalization and English correction on or off in the manager under 設定 → 打字.
- Fix a clear typo once the word is finished, such as `teh` to "the" and `githbu` to GitHub: swapped neighboring letters, or in longer words a doubled or missing repeated letter. Deleting the space brings back what was typed. Set `auto_correct = off` to turn off both this and the model's reading of names.
- Suggest the rest of an English word in gray, such as `ub` after `gith`. Tab or → finishes the word in the composition.
- Add professional terms, community names and brands to the English word list. The model no longer turns a name into another word, such as `windows` into `window`.

## 1.15.12 — 2027-01-01

- Use the existing on-device language model to compare single-character alternatives in the surrounding clause. This helps distinguish 你在改的同時 from 你再改一次 and 定位問題 from 餐廳訂位問題, including when part of the sentence is already in the editor.
- Keep the same context when a second prediction pass revisits a correction. Added 46 regression cases covering continuous typing, split input and cursor edits.

## 1.15.11 — 2027-01-01

- Explore up to three dictionary choices at each fork while keeping the original decoder candidates first. The model scores independent branches together and shares their common prefix.
- Start predictions sooner after a completed syllable when the worker is free. Reuse both ranking batches and matching final-token scores on the bundled CPU model.

## 1.15.10 — 2027-01-01

- Start accepting input while the language model loads. The manager retries each connection separately and can copy a diagnostic summary without input text.
- Verify Windows keyboard registration and service readiness during setup. Reuse a verified installer after a cancelled update. Ignore stale candidate clicks.
- Add Arch session repair with `./install.sh --repair`, detect outdated Classic UI and recheck pending reloads.
- Stage both desktop installers in one release and verify their checksums before publishing.

## 1.15.9 — 2027-01-01

- Write 分支 instead of 分之 unless a number comes before it, as in 目前分支 and 切換分支時. Fractions such as 三分之一 still work, including after digits you have already typed.
- Stop counting pieces of longer words, such as 責人 from 負責人, as frequent words of their own.
- On Windows, disconnect programs from the input method's background process once they are idle and no longer in front. Typing in many programs could use up its connections, leaving newly opened ones without the language model, history or settings.
- On Windows, start the background process again for everyone who is signed in after an update, not only for whoever installed it.
- On Windows, uninstalling with another administrator account also takes 澄意注音 off the keyboard list of everyone who is signed in.
- On Windows, opening settings starts the background service if needed and reconnects automatically. The installer, shortcuts and input method now share the current icon.
- On Arch Linux, skip downloads when the installed version is current or newer.

- Type digits and arithmetic symbols with the numeric keypad instead of Zhuyin, on both Linux and Windows. While you are composing they join the text as they are. The digits above the letters still type Zhuyin, and both choose candidates in an open list.
- With Num Lock off on Linux, the keypad's arrow, Home, End, Page Up, Page Down and Delete keys work in the composition and the candidate list.

## 1.15.8 — 2026-12-31

- Fix the input method icon showing as a broken image after an update on Linux, in DankMaterialShell and other tray hosts that were already running.

## 1.15.7 — 2026-12-31

- Let the language model look for one more conversion among the dictionary words that match your keys, including words that the usual candidate limit leaves out. It competes with the original conversion under the same scoring.
- Keep corrections made from the surrounding text as you continue typing.

## 1.15.6 — 2026-12-31

- Choose verbs more reliably after 來, 去 and similar directional phrases, such as 盯 in place of its homophones. This also works when the phrase was already committed, and the language model no longer overrides it.

## 1.15.5 — 2026-12-31

- Fix the tray icon showing as a missing image in Quickshell-based desktop shells. The input method now refers to its icon by theme name.

## 1.15.4 — 2026-12-31

- Run the language model several times faster on processors with AVX2 when using the release package. The daemon picks the matching build at startup, and older x86-64 processors keep the compatible one. Packages built on your own machine already had this speed.

## 1.15.3 — 2026-12-31

- Match the Vocabulary, Models, Plugins and Settings pages to the home page. Cards follow their content height, with scrolling available when needed.

## 1.15.2 — 2026-12-31

- Fix the Fcitx5 tray icon on fresh installations. Reloading Fcitx5 after an upgrade now picks up revised artwork.

## 1.15.1 — 2026-12-31

### Typing accuracy

- Infer unlisted compounds using character positions and shared partners in the installed dictionary. This works with the optional language model disabled.
- Reconsider word boundaries when a rare reading fits the surrounding characters. Keep manual choices intact.
- Keep a following syllable available to the next word when the word boundary is uncertain.
- Delay sliding across uncertain boundaries so later syllables can correct earlier characters in a long word. The preedit can temporarily exceed its configured length.

## 1.14.0 — 2026-12-31

### Typing accuracy

- Add 校驗, 校驗碼 and 校驗和 with both ㄐㄧㄠˋ and ㄒㄧㄠˋ readings, plus 檢查碼 and 雜湊值.
- Improve common homophones in context, including 再想一想, 婦女再就業, 省得, 餓得前胸貼後背, 股票作手 and 作為早餐.
- Add Taiwanese indigenous peoples and languages, place names, roads and transport facilities.

### Personal spelling

- Learn 台／臺, 裡／裏 and 了解／瞭解 from repeated manual choices and apply them to related words in new fields. The spelling already used before the cursor takes priority. Clearing automatic history resets these preferences.

### Performance

- Skip language model reranking more often when the decoder is already confident.
- Score fewer candidates for long Chinese sentences on the CPU, keeping suggestions at different positions and close alternatives.

### Development

- Report minimum edits per 100 characters and top-three and top-five coverage in evals. Replay also reports manual selections and correction reversals.

[Compare with 1.13.0](https://github.com/baihufox3210/chengyi-ime/compare/v1.13.0...v1.14.0)

## 1.13.0 — 2026-12-31

### Performance

- Compact the lexicon, English word list and Bigram tables. Read compatible mapped indexes directly and reclaim dictionary pages on Linux after inactivity.
- Cache word IDs and reuse decoder storage to reduce allocation and copying during typing.
- Reduce recurrent state and scratch buffers for small CPU models. Use two inference threads by default to keep typing responsive. Set `llm_threads = auto` on GNU Linux for adaptive scheduling.
- Cancel superseded predictions without locking the work queue during each cancellation check.

### Compatibility

- The new reader supports older dictionary files. Upgrade the daemon with the bundled data files. Reinstall matching data if downgrading.
- This release also includes the incremental decoding improvements and prediction cancellation fixes listed under 1.12.0.

## 1.12.0 — 2026-12-30

### Performance

- Reuse syllable boundaries and dynamic programming results for unchanged input when typing or deleting keys.
- Cache decoding results and reduce temporary allocations during candidate selection and typo correction.

### Fixes

- Turning off the language model now clears its pending suggestion immediately. Tab can no longer accept stale text, and late predictions are discarded even after the model is turned back on.
- Default Cargo builds now use the same x86-64 instruction baseline as release packages, preventing crashes on older CPUs when loading the model. If you previously built with the llama feature, run `cargo clean -p llama-cpp-sys-2` once before rebuilding.

### Maintenance

- Split candidate generation, composition, prediction, daemon data loading, history handling and CLI commands into smaller modules.
- Add regression tests for incremental segmentation, decoding and prediction cancellation.

[Compare with 1.11.0](https://github.com/baihufox3210/chengyi-ime/compare/v1.11.0...v1.12.0)
