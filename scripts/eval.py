#!/usr/bin/env python3
"""Speaks the sentences of eval.tsv with macOS voices, dictates them through the real pipeline and scores the text.

  scripts/eval.py [--cli target/release/tinyflow-cli] [--cli OTHER ...] [--voices A,B] [--cli-args "--lang en"]

Several --cli compare builds on the same audio. Besides the sentences: silence, noise, very quiet speech, speech from
the first sample on, one-word dictations and a dictation of over a minute. macOS only (uses `say`).
"""
import argparse, array, collections, concurrent.futures as cf, hashlib, pathlib, random, re, shlex, subprocess, sys, tempfile, wave

ROOT = pathlib.Path(__file__).resolve().parent.parent
p = argparse.ArgumentParser()
p.add_argument("--cli", action="append")
p.add_argument("--voices", default="Aman,Tara,Samantha,Daniel")
p.add_argument("--cli-args", default="--lang en")
p.add_argument("--dir", default=str(pathlib.Path(tempfile.gettempdir()) / "tinyflow-eval"), help="where the audio is kept")
a = p.parse_args()
clis, voices = a.cli or [str(ROOT / "target/release/tinyflow-cli")], a.voices.split(",")
out = pathlib.Path(a.dir)
out.mkdir(parents=True, exist_ok=True)


def say(voice, text):
    f = out / (hashlib.sha1(f"{voice}\n{text}".encode()).hexdigest()[:16] + ".wav")
    if not f.exists():
        subprocess.run(["say", "-v", voice, "-o", f, "--data-format=LEI16@16000", text], check=True)
    return f


def read(f):
    with wave.open(str(f)) as w:
        return array.array("h", w.readframes(w.getnframes()))


def write(name, x):
    f = out / name
    with wave.open(str(f), "wb") as w:
        w.setnchannels(1), w.setsampwidth(2), w.setframerate(16000), w.writeframes(array.array("h", x).tobytes())
    return f


def plain(t):
    """Case, sentence punctuation and hyphens do not count; signs and marks inside numbers do."""
    return " ".join(re.sub(r"(?<!\d)[,.]|[,.](?!\d)|[?!;…]", " ", t.lower()).split())


def right(want, got):
    if want.startswith("="):
        return plain(want[1:]) == plain(got)
    return all(re.search(r"(?<![\w.,$₹-])" + re.escape(plain(w)) + r"(?![\w%]|[.,]\d)", plain(got)) for w in want.split("|"))


rows = [l.split("\t") for l in (ROOT / "scripts/eval.tsv").read_text().splitlines() if l and l[0] != "#"]
with cf.ThreadPoolExecutor(4) as ex:
    audio = list(ex.map(lambda x: say(*x), [(v, said) for v in voices for _, said, _ in rows]))
cases = [(k, v, f, said, lambda got, w=w: right(w, got)) for (v, (k, said, w)), f in zip([(v, r) for v in voices for r in rows], audio)]

random.seed(1)
cases.append(("silence", "-", write("silence.wav", [0] * 64000), "(nothing)", lambda g: not g.strip()))
cases.append(("silence", "-", write("noise.wav", [int(random.gauss(0, 60)) for _ in range(64000)]), "(noise)", lambda g: not g.strip()))
text = "Please send the report to everybody before the meeting starts tomorrow morning."
story = ("The first version of the plan was too long. We cut it down to the parts that matter. The team read it on Friday and sent their comments. "
         "Most of them were about the schedule. Nobody liked the early start. So we moved the whole thing to the afternoon. After that the work went quickly. "
         "The kitchen was painted and the floor was cleaned. My sister brought food for everybody. We ate outside because the weather was good. "
         "Later it began to rain and we went back in. In the evening we wrote down what was left to do. The list was shorter than we had feared. "
         "The next morning I called the office and told them the news. They were happy and asked for pictures. I promised to send them soon. ") * 2


def heard(want, share):
    w = plain(want).split()
    def check(got):
        have = collections.Counter(plain(got).split())
        return sum((collections.Counter(w) & have).values()) >= share * len(w)
    return check


for v in voices:
    x = read(say(v, text))
    cases.append(("quiet", v, write(f"quiet_{v}.wav", [s // 30 for s in x]), text, heard(text, 0.9)))
    k = next(i for i, s in enumerate(x) if abs(s) > 300)
    cases.append(("clipped start", v, write(f"start_{v}.wav", x[k:]), text, lambda g: plain(g).startswith("please send")))
    for word in ("Yes.", "Thank you."):
        cases.append(("one word", v, say(v, word), word, lambda g, w=word: plain(g) == plain(w)))
for v in voices[::2]:
    cases.append(("long", v, say(v, story), "(over a minute)", heard(story, 0.93)))


def dictate(job):
    cli, part = job
    r = subprocess.run([cli, "transcribe", "--threads", "2", "--models", ROOT / "models", *shlex.split(a.cli_args), *[c[2] for c in part]], capture_output=True, text=True)
    # a long dictation has paragraphs: it comes alone
    lines = [r.stdout] if len(part) == 1 else r.stdout.split("\n")[:-1]
    if r.returncode or len(lines) != len(part):
        sys.exit(f"{cli}: {len(lines)} texts for {len(part)} recordings\n{r.stderr[-500:]}")
    return lines


N = 4
kinds = list(dict.fromkeys(c[0] for c in cases))
for cli in clis:
    long, short = [[c for c in cases if (c[0] == "long") == x] for x in (True, False)]
    parts = [[c] for c in long] + [short[k::N] for k in range(N)]
    with cf.ThreadPoolExecutor(N) as ex:
        texts = list(ex.map(dictate, [(cli, q) for q in parts]))
    score, wrong = {k: [0, 0] for k in kinds}, collections.Counter()
    for part, got in zip(parts, texts):
        for (kind, voice, _, said, ok), g in zip(part, got):
            score[kind][1] += 1
            if ok(g):
                score[kind][0] += 1
            else:
                wrong[(kind, said, g.strip())] += 1
    print(f"\n{cli}: {sum(s[0] for s in score.values())} of {sum(s[1] for s in score.values())} right")
    print("  " + ", ".join(f"{k} {x}/{n}" for k, (x, n) in score.items()))
    for (kind, said, g), n in sorted(wrong.items()):
        print(f"  {n}x [{kind}] {said[:80]} -> {g[:110]!r}")
