#!/usr/bin/env python3
"""產生 data/zh/simplified-only.txt：臺灣不用的簡體字，建詞庫時不收這些單字。

  build_simplified_list.py --opencc OpenCC/data/dictionary --bpmfbase McBopomofo/Source/Data/BPMFBase.txt

一個字算「只在簡體用」要同時符合：
  - OpenCC（Apache-2.0）STCharacters 把它轉成別的字，經 TWVariants 換成臺灣字形後也不包含它自己，
    而且它不是 TSCharacters 的繁體字（排除 后、范、干、里 這類繁簡同形的字）；
  - 小麥注音（MIT）BPMFBase.txt 沒有把它標成 big5（排除 秘、庄、霉 這類臺灣也通行的字形）。
"""
import argparse


def read_dict(path):
    out = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            cols = line.rstrip("\n").split("\t")
            if len(cols) == 2:
                out[cols[0]] = cols[1].split()
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--opencc", required=True, help="OpenCC 的 data/dictionary 資料夾")
    ap.add_argument("--bpmfbase", required=True, help="小麥注音 Source/Data/BPMFBase.txt")
    a = ap.parse_args()
    st = read_dict(f"{a.opencc}/STCharacters.txt")
    ts = read_dict(f"{a.opencc}/TSCharacters.txt")
    tw = read_dict(f"{a.opencc}/TWVariants.txt")
    big5 = set()
    with open(a.bpmfbase, encoding="utf-8") as f:
        for line in f:
            cols = line.split()
            if len(cols) >= 5 and cols[-1] == "big5":
                big5.add(cols[0])
    chars = sorted(
        c for c, targets in st.items()
        if c not in {tw.get(t, [t])[0] for t in targets} and c not in ts and c not in big5
    )
    print("# 由 scripts/build_simplified_list.py 產生：臺灣不用的簡體字，建詞庫時不收這些單字。")
    print("# 來源：OpenCC STCharacters／TSCharacters／TWVariants（Apache-2.0），")
    print("#       小麥注音 BPMFBase.txt 的 big5 標記（MIT）")
    for c in chars:
        print(c)


if __name__ == "__main__":
    main()
