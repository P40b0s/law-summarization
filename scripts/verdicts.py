# Мнение модели: вся страница портала против фрагмента с наименованием. Аргументы: каталог выгрузки, адрес llama-server.
# Ответ ограничивается схемой из выгрузки (schema.json), как в сервисе с ai.structured_output = true;
# NO_SCHEMA=1 - без схемы, для сравнения
import base64, glob, json, os, re, sys, time, urllib.request
d, url = sys.argv[1], sys.argv[2]
schema_path = f"{d}/schema.json"
schema = None if os.environ.get("NO_SCHEMA") or not os.path.exists(schema_path) else json.load(open(schema_path))
def ask(png, prompt):
    body = {"model": "m", "temperature": 0, "max_tokens": 400, "messages": [{"role": "user", "content": [
        {"type": "image_url", "image_url": {"url": "data:image/png;base64," + base64.b64encode(open(png, "rb").read()).decode()}},
        {"type": "text", "text": prompt}]}]}
    if schema is not None:
        body["response_format"] = {"type": "json_schema", "json_schema": {"name": "answer", "strict": True, "schema": schema}}
    req = urllib.request.Request(url + "/v1/chat/completions", json.dumps(body).encode(), {"Content-Type": "application/json"})
    t = time.time()
    r = json.load(urllib.request.urlopen(req, timeout=600))
    content = r["choices"][0]["message"]["content"]
    m = re.search(r'"match"\s*:\s*(true|false)', content)
    return (m.group(1) if m else "?"), time.time() - t, r["usage"]["prompt_tokens"], content
stats = {"page": [0, 0, 0.0, 0], "fragment": [0, 0, 0.0, 0]}
for exp in sorted(glob.glob(f"{d}/*.expected")):
    name = os.path.basename(exp)[:-len(".expected")]
    eo = name.split(".")[0]
    expected = open(exp).read().strip()
    line = f"{name:26} ожидается {expected:5}"
    for kind, png in (("page", f"{d}/{eo}.page.png"), ("fragment", f"{d}/{name}.fragment.png")):
        answer, sec, tokens, content = ask(png, open(f"{d}/{name}.{kind}.txt").read())
        ok = answer == expected
        s = stats[kind]; s[0] += 1; s[1] += ok; s[2] += sec; s[3] += tokens
        line += f" | {kind}: {answer:5} {'ok ' if ok else 'ОШИБКА'} {sec:5.1f}с {tokens}т"
        if not ok: line += f" [{content.strip()[:150]!r}]"
    print(line, flush=True)
for kind, (n, ok, sec, tokens) in stats.items():
    print(f"{kind}: верно {ok} из {n}, в среднем {sec / max(n, 1):.1f} с, {tokens // max(n, 1)} токенов запроса")
