#!/usr/bin/env python3
"""自建詞頻與詞對統計：只用授權寬鬆的來源，不依賴其他輸入法的資料檔。

子指令（通常由 scripts/build_stats.sh 依序呼叫）：

  build_stats.py lexicon --base 詞庫.tsv --mcbopomofo 資料夾
                 [--unigram-counts 檔案 | --continuation 檔案] [--mcbopomofo-weight 2] [--corpus-weight 1]
      以 scripts/convert_chewing.py 產生的詞庫為底（讀音與破音字比例沿用新酷音），
      把每個詞的頻率換成混合詞頻 P(詞)：
        小麥注音 phrase.occ（MIT）與自備語料的詞次（ime-cli ngram --counts）依權重加權平均；
      再補上小麥注音 BPMFMappings.txt 有、新酷音沒有的詞。
      加 --continuation bigram-counts.tsv 時，語料那一份改用 Kneser-Ney 的接續機率
        N1+(·詞) / N1+(··)（有幾個不同的前詞接過這個詞），而不是詞次：
        「香港」常接在「香」後面不代表它常單獨出現，接續機率比詞次更適合當內插的低階分布。
      詞的成本是 -ln P(詞)，也就是內插 bigram 的低階分布。
      最後做 adjust 的兩項修正（見下）。

  build_stats.py adjust --lexicon 詞庫.tsv [--simplified 清單] [--readings 比例表]
      修正已經建好的詞庫（例如 release 裡的 lexicon-*.tsv），輸出到標準輸出：
        - 拿掉 data/zh/simplified-only.txt 列的簡體單字（个、这、来…）：
          它們混在新酷音詞庫裡，「个 ㄍㄜ˙」的頻率比「個 ㄍㄜ˙」高，打輕聲時會出簡體字；
        - 重新分配多音字的讀音比例：單字的頻率是照新酷音各讀音的比例分的，很多字把頻率給了冷僻讀音
          （胖 ㄆㄢˊ、汗 ㄏㄢˊ、斜 ㄒㄧㄚˊ 各佔 100%，比 ㄅㄧˋ 佔 8% 而蓋過「必」）。
          改用這個字在多字詞裡的讀音比例（胖子、流汗、傾斜），各字的總頻率不變；
          單獨用和在詞裡讀音不同的字（和、得、還、重）用 data/zh/char-readings.tsv 的人工比例。
          比例是配合 bigram 調的，沒有給 --readings 時不做這一項（fetch_lexicon.sh 的基礎詞庫沒有詞對）。

  build_stats.py bigram --lexicon 上一步的詞庫 [--arpa bigram_p50.arpa] [--counts bigram-counts.tsv
                 --unigram-counts unigram-counts.tsv] [--arpa-weight 3] [--corpus-weight 3]
                 [--discount 0.75] [--keep 12000000]
      建內插 bigram：P(詞|前詞) = P*(詞|前詞) + 剩餘質量(前詞) × P(詞)。
        ARPA 的 P* 是它列出的機率，剩餘質量是 1 減掉這些機率的總和；
        語料的 P* 是絕對折扣後的次數比例 (c - D) / c(前詞)，剩餘質量是被折掉與沒寫出的部分。
        各來源是完整的模型（不認得的前詞就整個退到 P(詞)），再依權重線性平均。
      換成 chengyi-ime 的格式：
        加分 = ln(1 + P*(詞|前詞) / (剩餘質量 × P(詞)))，退避成本 = -ln 剩餘質量；
        解碼成本 -ln P(詞) + 退避成本 - 加分 正好是 -ln P(詞|前詞)。
      依 P(前詞)·P*·加分 留下前 keep 組；`。` 代表句首與句尾。

  build_stats.py fragments --lexicon 詞庫.tsv --bigram bigram.tsv --variants data/zh/moe-preferred.tsv
                 --headwords 簡編本.zip --lexicon-out 檔案 --bigram-out 檔案
      降低「長詞片段」的獨立詞頻。phrase.occ 的次數連長詞裡的片段也算：「責人」來自「負責人」、
      「看起」來自「看起來」、「分之」來自「百分之五」，單獨打時卻照這個次數蓋過真正的詞（分支）。
      四項證據都成立才調降：
        - 接過它的前詞種類，比同頻率的詞少很多（少 FRAGMENT_GAP 以上，取自然對數）；
        - 詞對能解釋的出現機率不到 FRAGMENT_EXPLAINED；
        - 出現在長詞中間或結尾，這些長詞的頻率總和至少有它的 FRAGMENT_INSIDE（一半）；
          開頭的片段不算，「越來」是打「越來越」時一定會經過的狀態；
        - 不是教育部簡編本的詞目（「會心」雖然在「會心一笑」裡，也能單獨用）。
      只動退避用的低階分布：詞對的加分會反向補回，已知前詞後面的 P(詞|前詞) 不變。
      每個讀音調降後都不低於 FRAGMENT_MIN_FREQ，才不會輸給辭典收了、語料卻沒見過的罕用詞。
      異體寫法共用證據：--variants 列的字（台／臺），以及長詞兩種寫法都收的字（琳瑯滿目／琳琅滿目）。
      總頻率變小會讓每個詞的成本都跟著變，所以輸出 `#! word-penalty` 補回，其他詞的成本不變。

  build_stats.py ptt --csv Gossiping-QA-Dataset-2_0.csv [--exclude 評估檔]...
      把 PTT 八卦版問答語料（zake7749/Gossiping-Chinese-Corpus）的標題與推文各當一行語料輸出：
      去掉網址、「沒有資料」、不到兩個漢字與重複的行，
      並略過和評估檔有連續 8 個漢字相同的行，避免評估分數虛高。

來源：
  - 新酷音詞庫 libchewing-data dict/chewing（LGPL-2.1-or-later）：詞與讀音。
  - 小麥注音 McBopomofo Source/Data（MIT）：phrase.occ 詞頻、BPMFMappings.txt 詞與讀音。
  - data/zh/simplified-only.txt：由 OpenCC（Apache-2.0）與小麥注音 BPMFBase.txt 產生的簡體字清單。
  - 新酷音詞庫 libchewing-data dict/chewing_v4/bigram_p50.arpa（CC BY 4.0）：詞對機率。
  - PTT 八卦版問答語料（選用）：zake7749/Gossiping-Chinese-Corpus，repo 以 Apache-2.0 授權，
    文字原為 PTT 使用者所寫；只用來統計次數，不隨專案散布。
  - 自備語料（選用）：由使用者提供，授權依語料而定。
"""
import argparse
import bisect
import collections
import csv
import heapq
import importlib.util
import itertools
import math
import re
import statistics
import sys
from pathlib import Path

BOUNDARY = "。"
SOURCE_STARTS = ("<s>",)
SOURCE_ENDS = ("</s>",)
MIN_BONUS = 0.05
MIN_BACKOFF = 1e-3
LEFTOVER_FLOOR = 1e-3
BOUNDARY_PROB = 1e-2


def is_han(c):
    return "一" <= c <= "鿿" or "㐀" <= c <= "䶿" or "豈" <= c <= "﫿"


def han_word(w):
    return bool(w) and all(is_han(c) for c in w)


def data_lines(path):
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.rstrip("\r\n")
            if line.strip() and not line.startswith("#"):
                yield line


def read_lexicon(path):
    rows = []
    for line in data_lines(path):
        cols = line.split("\t")
        if len(cols) < 3:
            sys.exit(f"{path}：格式錯誤：{line}")
        rows.append((cols[0], " ".join(cols[1].split()), float(cols[2])))
    return rows


def normalize(counts):
    total = sum(counts.values())
    return {w: n / total for w, n in counts.items()} if total > 0 else {}


def read_occ(path):
    occ = {}
    for line in data_lines(path):
        cols = line.split()
        if len(cols) >= 2 and han_word(cols[0]):
            n = float(cols[1])
            if n > 0:
                occ[cols[0]] = occ.get(cols[0], 0.0) + n
    return occ


def read_unigram_counts(path):
    counts = {}
    for line in data_lines(path):
        w, n = line.split("\t")[:2]
        if han_word(w):
            counts[w] = float(n)
    return counts


def read_continuation(path):
    """Kneser-Ney 接續次數 N1+(·詞)：有幾個不同的前詞接過這個詞（句首 `。` 也算一個前詞）。"""
    counts = collections.defaultdict(float)
    for line in data_lines(path):
        _, word = line.split("\t")[:2]
        if han_word(word):
            counts[word] += 1.0
    return counts


def mix(dists):
    """依權重平均多個機率分布；某來源沒有的詞當 0。"""
    total_w = sum(w for _, w in dists)
    out = collections.defaultdict(float)
    for dist, w in dists:
        for k, p in dist.items():
            out[k] += p * w / total_w
    return out


def cmd_lexicon(a):
    base = read_lexicon(a.base)
    dists = [(normalize(read_occ(f"{a.mcbopomofo}/phrase.occ")), a.mcbopomofo_weight)]
    if a.continuation:
        dists.append((normalize(read_continuation(a.continuation)), a.corpus_weight))
    elif a.unigram_counts:
        dists.append((normalize(read_unigram_counts(a.unigram_counts)), a.corpus_weight))
    p_word = mix(dists)
    floor = min(p_word.values()) * 0.5

    reading_total = collections.defaultdict(float)
    for w, _, f in base:
        reading_total[w] += f
    scale = a.scale or sum(f for _, _, f in base)
    out = []
    seen = set()
    for w, r, f in base:
        p = p_word.get(w, floor) if han_word(w) else f / scale
        out.append((w, r, p * scale * f / reading_total[w]))
        seen.add(w)
    added = 0
    for line in data_lines(f"{a.mcbopomofo}/BPMFMappings.txt"):
        cols = line.split()
        if len(cols) < 2:
            continue
        w, r = cols[0], " ".join(cols[1:])
        if w in seen or w not in p_word or not han_word(w) or len(r.split()) != len(w):
            continue
        out.append((w, r, p_word[w] * scale))
        seen.add(w)
        added += 1

    out = adjust(out, read_simplified(a.simplified), read_char_readings(a.readings))

    w = sys.stdout.write
    w("# 由 scripts/build_stats.py lexicon 產生：新酷音詞庫（LGPL-2.1-or-later）的詞與讀音，\n")
    w("# 詞頻混合小麥注音 phrase.occ（MIT）")
    w("與自備語料詞次" if a.unigram_counts else "")
    w("\n")
    for word, reading, f in out:
        w(f"{word}\t{reading}\t{f:.6g}\n")
    print(f"詞庫 {len(out)} 筆，補上小麥注音 {added} 個詞", file=sys.stderr)


# 沒有證據的讀音留下的比例：仍選得到，但不會蓋過同音的常用字。
RARE_READING = 0.0005
# 多字詞裡的輕聲（妹妹 ㄇㄟ˙、謝謝 ㄒㄧㄝ˙）很少單獨出現，不能直接當單字的讀音比例。
NEUTRAL_READING = 0.1
# 變調寫法（不 ㄅㄨˊ、一 ㄧˊ／ㄧˋ）是刻意收錄的，比例照舊。
SANDHI = frozenset("一不")
# 多字詞的頻率總和至少要有單字頻率的這個比例，才足以推算讀音。
MIN_EVIDENCE = 0.02


def read_simplified(path):
    return {line.strip() for line in data_lines(path)} if path else set()


def read_char_readings(path):
    """data/zh/char-readings.tsv：字 → {讀音: 比例}，比例合計為 1。"""
    table = {}
    for line in data_lines(path) if path else ():
        char, *pairs = line.split("\t")
        shares = {reading: float(share) for reading, share in (pair.split() for pair in pairs)}
        if len(char) != 1 or char in table or not shares or min(shares.values()) <= 0:
            raise ValueError(f"讀音比例表格式錯誤：{line}")
        total = sum(shares.values())
        table[char] = {reading: share / total for reading, share in shares.items()}
    return table


def in_word_readings(rows):
    """多字詞裡每個字各讀音的頻率總和。"""
    seen = collections.defaultdict(lambda: collections.defaultdict(float))
    for w, r, f in rows:
        syllables = r.split()
        if len(w) > 1 and len(w) == len(syllables):
            for c, y in zip(w, syllables):
                seen[c][y] += f * (NEUTRAL_READING if y.endswith("˙") else 1.0)
    return seen


def adjust(rows, simplified, readings):
    """拿掉簡體單字；有比例表時再重新分配多音字各讀音的頻率（每個字的總頻率不變）。"""
    before = len(rows)
    rows = [(w, r, f) for w, r, f in rows if not (len(w) == 1 and w in simplified)]
    print(f"拿掉簡體單字 {before - len(rows)} 筆", file=sys.stderr)
    if not readings:
        return rows
    current = collections.defaultdict(dict)
    for w, r, f in rows:
        if len(w) == 1:
            current[w][r] = current[w].get(r, 0.0) + f
    evidence = in_word_readings(rows)
    target = {}
    for c, by_reading in current.items():
        total = sum(by_reading.values())
        shares = readings.get(c)
        if shares is None:
            found = {r: evidence[c].get(r, 0.0) for r in by_reading}
            seen = sum(found.values())
            if len(by_reading) < 2 or c in SANDHI or seen <= total * MIN_EVIDENCE:
                continue
            shares = {r: f / seen for r, f in found.items()}
        shares = {r: max(shares.get(r, 0.0), RARE_READING) for r in {**by_reading, **shares}}
        scale = total / sum(shares.values())
        target[c] = {r: share * scale for r, share in shares.items()}
    out = []
    written = set()
    for w, r, f in rows:
        if w in target:
            if w not in written:
                written.add(w)
                out.extend((w, reading, freq) for reading, freq in target[w].items())
        else:
            out.append((w, r, f))
    print(f"重新分配 {len(target)} 個多音字的讀音", file=sys.stderr)
    return out


def cmd_adjust(a):
    out = adjust(read_lexicon(a.lexicon), read_simplified(a.simplified), read_char_readings(a.readings))
    w = sys.stdout.write
    steps = "拿掉簡體單字、重新分配多音字的讀音比例" if a.readings else "拿掉簡體單字"
    w(f"# 由 scripts/build_stats.py adjust 修正：{steps}\n")
    with open(a.lexicon, encoding="utf-8") as f:
        for line in f:
            if line.startswith("#"):
                w(line)
            elif line.strip():
                break
    for word, reading, f in out:
        w(f"{word}\t{reading}\t{f:.6g}\n")


def word_probs(lexicon_path):
    freq = collections.defaultdict(float)
    for w, _, f in read_lexicon(lexicon_path):
        if han_word(w):
            freq[w] += f
    return normalize(freq)


def read_arpa(path, vocab):
    """讀 ARPA 的 \\2-grams：「log10 機率 前詞 後詞 [退避]」，回傳 前詞 → {後詞: P(後詞|前詞)}。

    `<s>` 與 `</s>` 都換成 `。`；只留兩個詞都在詞庫（或是 `。`）的詞對。
    """
    rows = collections.defaultdict(dict)
    section = None
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if line.startswith("\\"):
                section = line
                continue
            if section != "\\2-grams:" or not line:
                continue
            cols = line.split()
            if len(cols) < 3:
                continue
            prev, word = cols[1], cols[2]
            if prev in SOURCE_STARTS:
                prev = BOUNDARY
            if word in SOURCE_ENDS:
                word = BOUNDARY
            if prev in SOURCE_ENDS or word in SOURCE_STARTS:
                continue
            if not known(prev, vocab) or not known(word, vocab) or prev == word == BOUNDARY:
                continue
            rows[prev][word] = 10 ** float(cols[0])
    return rows


def read_counts(bigram_path, unigram_path, vocab, discount):
    """語料詞對次數做絕對折扣：P*(後詞|前詞) = (c - D) / c(前詞)，回傳 前詞 → {後詞: P*}。

    次數低於 --min-count 而沒寫出的詞對，機率自然留在剩餘質量裡。
    """
    history = {}
    for line in data_lines(unigram_path):
        w, n = line.split("\t")[:2]
        history[w] = float(n)
    rows = collections.defaultdict(dict)
    for line in data_lines(bigram_path):
        prev, word, n = line.split("\t")[:3]
        if not known(prev, vocab) or not known(word, vocab) or prev == word == BOUNDARY:
            continue
        h = history.get(prev)
        n = float(n) - discount
        if h and n > 0:
            rows[prev][word] = n / h
    return rows


def known(w, vocab):
    return w == BOUNDARY or w in vocab


def boundary_prob(unigram_path):
    """句尾 `。` 的單詞機率：語料的段落數除以詞次；沒有語料時用 1/10。"""
    if not unigram_path:
        return 0.1
    counts = {}
    for line in data_lines(unigram_path):
        w, n = line.split("\t")[:2]
        counts[w] = float(n)
    total = sum(counts.values())
    return counts.get(BOUNDARY, 0.0) / total if total > 0 else 0.1


def cmd_bigram(a):
    p_word = word_probs(a.lexicon)
    vocab = set(p_word)
    sources = []
    if a.arpa:
        sources.append((read_arpa(a.arpa, vocab), a.arpa_weight))
    if a.counts:
        if not a.unigram_counts:
            sys.exit("--counts 需要搭配 --unigram-counts")
        sources.append((read_counts(a.counts, a.unigram_counts, vocab, a.discount), a.corpus_weight))
    if not sources:
        sys.exit("至少要給 --arpa 或 --counts")
    for rows, _ in sources:
        print(f"來源詞對 {sum(map(len, rows.values()))} 組，前詞 {len(rows)} 個", file=sys.stderr)
    p_end = boundary_prob(a.unigram_counts)

    scored = []
    backoff = {}
    total_w = sum(w for _, w in sources)
    for prev in set().union(*(rows.keys() for rows, _ in sources)):
        p_star = collections.defaultdict(float)
        left = 0.0
        for rows, w in sources:
            dist = rows.get(prev)
            if not dist:
                left += w / total_w
                continue
            seen = sum(dist.values())
            left += max(1.0 - seen, LEFTOVER_FLOOR) * w / total_w
            scale = min(1.0, (1.0 - LEFTOVER_FLOOR) / seen) * w / total_w
            for word, p in dist.items():
                p_star[word] += p * scale
        backoff[prev] = -math.log(left)
        p_prev = BOUNDARY_PROB if prev == BOUNDARY else p_word.get(prev, 0.0)
        for word, ps in p_star.items():
            pw = p_end if word == BOUNDARY else p_word[word]
            bonus = math.log1p(ps / (left * pw))
            if bonus >= MIN_BONUS:
                scored.append((p_prev * ps * bonus, prev, word, bonus))
    kept = heapq.nlargest(a.keep, scored)
    kept.sort(key=lambda r: (r[1], r[2]))
    w = sys.stdout.write
    w(f"# 由 scripts/build_stats.py bigram 產生的內插 bigram（{BOUNDARY} 為句首與句尾）：\n")
    w("#   前詞<TAB>後詞<TAB>加分 ln(1 + P*(後詞|前詞) / (剩餘質量 × P(後詞)))\n")
    w("#   前詞<TAB><TAB>退避成本 -ln 剩餘質量（每個接在前詞後面的詞都要付）\n")
    for prev in sorted(backoff):
        if backoff[prev] >= MIN_BACKOFF:
            w(f"{prev}\t\t{backoff[prev]:.4f}\n")
    for _, prev, word, bonus in kept:
        w(f"{prev}\t{word}\t{bonus:.4f}\n")
    print(f"詞對 {len(kept)} 組（候選 {len(scored)} 組），退避 {len(backoff)} 個前詞", file=sys.stderr)


# 前詞種類比同頻率的詞少多少（自然對數）才算片段；調降時保留 FRAGMENT_SLACK 的正常差異。
FRAGMENT_GAP = 2.0
FRAGMENT_SLACK = 1.0
FRAGMENT_LIMIT = 4.0
FRAGMENT_EXPLAINED = 0.5
FRAGMENT_INSIDE = 0.5
# 頻率太低的詞，前詞種類的估計不可靠：不判斷，也不把其他詞降到這以下。
# 要明顯高於 apply_moe.py 給辭典補充詞的 35，否則「一無」會輸給語料沒見過的「咿唔」。
FRAGMENT_MIN_FREQ = 100.0
# 每個頻率區間至少要有這麼多詞，才能拿中位數當標準。
FRAGMENT_BAND = 30


def variant_key(path):
    """把只差一個字的異體寫法歸成一類，回傳 詞 → 共用的鍵。"""
    parent = {}

    def root(c):
        while parent.get(c, c) != c:
            c = parent[c]
        return c

    for line in data_lines(path):
        cols = line.split("\t")
        for other in cols[3].split() if len(cols) > 3 else ():
            if len(other) == len(cols[0]):
                diff = [(a, b) for a, b in zip(cols[0], other) if a != b]
                if len(diff) == 1:
                    parent[root(diff[0][1])] = root(diff[0][0])
    return lambda w: "".join(map(root, w))


def shared_spellings(rows):
    """從長詞找異體寫法：琳瑯滿目與琳琅滿目同音、只差一個字，所以「琳瑯」也是「琳琅」。"""
    same_reading = collections.defaultdict(set)
    for w, r, _ in rows:
        if len(w) > 2:
            same_reading[r].add(w)
    shared = collections.defaultdict(set)
    for words in same_reading.values():
        for a, b in itertools.permutations(words, 2):
            diff = [i for i, (x, y) in enumerate(zip(a, b)) if x != y]
            if len(a) != len(b) or len(diff) != 1:
                continue
            for i in range(diff[0] + 1):
                for j in range(max(diff[0] + 1, i + 2), len(a) + 1):
                    if j - i < len(a):
                        shared[a[i:j]].add(b[i:j])
    return shared


def headwords(path):
    """教育部簡編本的詞目，讀法與 apply_moe.py 相同。"""
    spec = importlib.util.spec_from_file_location("apply_moe", Path(__file__).with_name("apply_moe.py"))
    moe = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(moe)
    return {word for word, _ in moe.moe_readings(path)}


def usual_variety(freq, variety):
    """同頻率的詞通常接過幾種前詞：回傳 ln 頻率 → ln(1 + 前詞種類) 的中位數（線性內插）。"""
    bands = collections.defaultdict(list)
    for w, f in freq.items():
        if len(w) > 1 and f >= FRAGMENT_MIN_FREQ:
            bands[int(2 * math.log(f))].append((math.log(f), math.log1p(variety[w])))
    points = sorted(
        (statistics.mean(x for x, _ in b), statistics.median(y for _, y in b))
        for b in bands.values()
        if len(b) >= FRAGMENT_BAND
    )
    if len(points) < 2:
        sys.exit("詞庫太小，無法估計前詞種類")
    xs = [x for x, _ in points]

    def usual(x):
        i = min(max(bisect.bisect(xs, x), 1), len(points) - 1)
        (x0, y0), (x1, y1) = points[i - 1], points[i]
        return y0 + (y1 - y0) * (x - x0) / (x1 - x0)

    return usual


def fragment_cuts(freq, variety, explained, key, shared, headwords):
    """回傳 片段 → 獨立詞頻要調整的自然對數（負值）。"""
    inside = collections.Counter()
    for w, f in freq.items():
        parts = {w[i:j] for i in range(1, len(w)) for j in range(i + 2, len(w) + 1)}
        for part in parts:
            inside[part] += f
    best_variety = collections.Counter()
    best_explained = collections.Counter()
    for w in freq:
        k = key(w)
        best_variety[k] = max(best_variety[k], variety[w])
        best_explained[k] = max(best_explained[k], explained[w])
    usual = usual_variety(freq, variety)

    def evidence(table, w):
        return max(table[key(form)] for form in {w} | shared.get(w, set()))

    cuts = {}
    for w, f in freq.items():
        if w in headwords or len(w) < 2 or f < FRAGMENT_MIN_FREQ:
            continue
        if inside[w] < FRAGMENT_INSIDE * f:
            continue
        gap = usual(math.log(f)) - math.log1p(evidence(best_variety, w))
        if gap > FRAGMENT_GAP and evidence(best_explained, w) < FRAGMENT_EXPLAINED:
            cuts[w] = -min(gap - FRAGMENT_SLACK, FRAGMENT_LIMIT)
    return cuts


def cmd_fragments(a):
    rows = read_lexicon(a.lexicon)
    freq = collections.defaultdict(float)
    for w, _, f in rows:
        if han_word(w):
            freq[w] += f
    total = sum(freq.values())

    # 退避成本排在詞對前面，讀一次就夠。
    left = {}
    variety = collections.Counter()
    explained = collections.Counter()
    for line in data_lines(a.bigram):
        prev, word, score = line.split("\t")
        if not word:
            left[prev] = math.exp(-float(score))
        elif word in freq:
            p_prev = BOUNDARY_PROB if prev == BOUNDARY else freq.get(prev, 0.0) / total
            variety[word] += 1
            explained[word] += math.expm1(float(score)) * left.get(prev, 1.0) * p_prev

    dictionary = headwords(a.headwords)
    if not dictionary:
        sys.exit(f"{a.headwords}：沒有詞目")
    raw = fragment_cuts(
        freq, variety, explained, variant_key(a.variants), shared_spellings(rows), dictionary
    )
    lowered = [
        (w, r, max(f * math.exp(raw[w]), min(f, FRAGMENT_MIN_FREQ)) if w in raw else f)
        for w, r, f in rows
    ]
    after = collections.defaultdict(float)
    for w, _, f in lowered:
        after[w] += f
    cuts = {w: math.log(after[w] / freq[w]) for w in raw if after[w] < freq[w]}
    removed = sum(freq[w] - after[w] for w in cuts)
    before = sum(f for _, _, f in rows)
    with open(a.lexicon_out, "w", encoding="utf-8") as out:
        out.write(f"#! word-penalty {math.log(before / (before - removed)):.6f}\n")
        for w, r, f in lowered:
            out.write(f"{w}\t{r}\t{f:.6g}\n")
    with open(a.bigram, encoding="utf-8") as src, open(a.bigram_out, "w", encoding="utf-8") as out:
        for line in src:
            cols = line.rstrip("\n").split("\t")
            if len(cols) == 3 and cols[1] in cuts:
                bonus = math.log1p(math.expm1(float(cols[2])) * math.exp(-cuts[cols[1]]))
                line = f"{cols[0]}\t{cols[1]}\t{bonus:.4f}\n"
            out.write(line)
    print(f"調降 {len(cuts)} 個長詞片段的獨立詞頻", file=sys.stderr)


HAN = re.compile(r"[^\u4e00-\u9fff]")
URL = re.compile(r"https?://\S+|www\.\S+")
SPACE = re.compile(r"\s+")
OVERLAP = 8


def cmd_ptt(a):
    grams = set()
    for path in a.exclude:
        with open(path, encoding="utf-8") as f:
            for line in f:
                if line.startswith("#") or not line.strip():
                    continue
                cols = line.rstrip("\n").split("\t")
                for text in cols[1:] or cols:
                    han = HAN.sub("", text)
                    grams.update(han[i : i + OVERLAP] for i in range(len(han) - OVERLAP + 1))
    seen = set()
    kept = skipped = overlap = 0
    w = sys.stdout.write
    with open(a.csv, encoding="utf-8", newline="") as f:
        rows = csv.reader(f)
        if next(rows, None) != ["question", "answer"]:
            sys.exit(f"{a.csv} 的標題列不是 question,answer")
        for row in rows:
            for text in row[:2]:
                text = SPACE.sub(" ", URL.sub(" ", text)).strip()
                han = HAN.sub("", text)
                if text == "沒有資料" or len(han) < 2 or text in seen:
                    skipped += 1
                    continue
                if any(han[i : i + OVERLAP] in grams for i in range(len(han) - OVERLAP + 1)):
                    overlap += 1
                    continue
                seen.add(text)
                w(text + "\n")
                kept += 1
    print(f"PTT 語料 {kept} 行（略過 {skipped} 行，與評估檔重疊 {overlap} 行）", file=sys.stderr)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    lx = sub.add_parser("lexicon")
    lx.add_argument("--base", required=True, help="convert_chewing.py 產生的 lexicon.tsv")
    lx.add_argument(
        "--mcbopomofo", required=True, help="含 phrase.occ 與 BPMFMappings.txt 的資料夾"
    )
    lx.add_argument("--unigram-counts", help="ime-cli ngram --counts 的 unigram-counts.tsv")
    lx.add_argument(
        "--continuation",
        help="ime-cli ngram --counts 的 bigram-counts.tsv；語料那一份改用 Kneser-Ney 接續次數",
    )
    lx.add_argument("--mcbopomofo-weight", type=float, default=2.0)
    lx.add_argument("--corpus-weight", type=float, default=1.0)
    lx.add_argument("--scale", type=float, default=0.0, help="輸出頻率的總和（預設沿用底稿詞庫）")
    ad = sub.add_parser("adjust")
    for p in (lx, ad):
        p.add_argument("--simplified", help="不收的簡體單字清單（data/zh/simplified-only.txt）")
        p.add_argument("--readings", help="單獨用時的多音字讀音比例（data/zh/char-readings.tsv）；沒給就不重新分配讀音")
    ad.add_argument("--lexicon", required=True, help="要修正的 lexicon.tsv")
    bg = sub.add_parser("bigram")
    bg.add_argument("--lexicon", required=True)
    bg.add_argument("--arpa", help="libchewing-data dict/chewing_v4/bigram_p50.arpa")
    bg.add_argument("--counts", help="ime-cli ngram --counts 的 bigram-counts.tsv")
    bg.add_argument("--unigram-counts", help="ime-cli ngram --counts 的 unigram-counts.tsv")
    bg.add_argument("--arpa-weight", type=float, default=3.0)
    bg.add_argument("--corpus-weight", type=float, default=3.0)
    bg.add_argument("--discount", type=float, default=0.75, help="語料詞對次數的絕對折扣 D")
    bg.add_argument("--keep", type=int, default=12_000_000)
    fr = sub.add_parser("fragments")
    fr.add_argument("--lexicon", required=True)
    fr.add_argument("--bigram", required=True)
    fr.add_argument("--variants", required=True, help="異體寫法表（data/zh/moe-preferred.tsv）")
    fr.add_argument("--headwords", required=True, help="教育部《國語辭典簡編本》的 ZIP")
    fr.add_argument("--lexicon-out", required=True)
    fr.add_argument("--bigram-out", required=True)
    pt = sub.add_parser("ptt")
    pt.add_argument("--csv", required=True, help="Gossiping-QA-Dataset-2_0.csv")
    pt.add_argument("--exclude", action="append", default=[], help="評估檔，與其重疊的行會略過（可重複）")
    a = ap.parse_args()
    if a.cmd == "bigram" and not 0 <= a.discount < 2:
        sys.exit("--discount 必須介於 0 與 2")
    {
        "lexicon": cmd_lexicon,
        "adjust": cmd_adjust,
        "bigram": cmd_bigram,
        "fragments": cmd_fragments,
        "ptt": cmd_ptt,
    }[a.cmd](a)


if __name__ == "__main__":
    main()
