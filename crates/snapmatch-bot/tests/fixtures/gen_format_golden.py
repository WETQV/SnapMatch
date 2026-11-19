import sys, json, random
sys.path.insert(0, sys.argv[1]); out = sys.argv[2]
from utils.markdown_formatter import telegram_formatter as tf
rnd = random.Random(2011)
ATOMS = ["**жирный**", "*курсив*", "`код`", "__подч__", "_наклон_", "Q4_K_M", "file_name", "~~зачёрк~~", "[ссылка](https://ex.com/a?b=1)",
         "# Заголовок", "> цитата", "- пункт", "* пункт", "+ пункт", "```py\nprint(1)\n```", "```\nx = 1\n", "текст", " ", "\n", "\n\n",
         "😀", "**без конца", "*", "_", "`", "a*b*c", "2*3*4", "snake_case_name", "__init__", "**a** и *b*", "​", "1. пункт", "ok.", "!"]
def gen():
    return "".join(rnd.choice(ATOMS) for _ in range(rnd.randint(1, 12)))
cases = {"html": [], "plain": [], "has_md": []}
seen = set()
while len(cases["html"]) < 500:
    t = gen()
    if t in seen: continue
    seen.add(t)
    cases["html"].append({"in": t, "out": tf.force_html(tf._clean_hidden_characters(t))})
    cases["has_md"].append({"in": t, "out": tf._has_markdown(tf._clean_hidden_characters(t)) or "<pre><code>" in tf.force_html(t)})
for t in ["<b>x</b> и <i>y</i>", "a<br>b</p>c", "&lt;tag&gt; &amp;", "<pre><code>code</code></pre>", "<a href=\"u\">l</a>", "plain"]:
    cases["plain"].append({"in": t, "out": tf.html_to_plain_text(t)})
json.dump(cases, open(out, "w"), ensure_ascii=False, separators=(",", ":"))
print({k: len(v) for k, v in cases.items()})
