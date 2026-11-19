import sys, json, random, copy
sys.path.insert(0, sys.argv[1]); out = sys.argv[2]
import logging; logging.disable(logging.CRITICAL)
from bot.handlers.services import role_manager as rm, message_processor as mp, context_manager as cm, prompt_manager as pm
rnd = random.Random(1120)
WORDS = ["привет", "как дела", "ok", "", "Аня: hi", "длинный текст " * 12, "😀", "[изображение пользователя]", "код `x`", "```py\nprint(1)\n```"]
def rmsg():
    role = rnd.choice(["user", "user", "assistant", "system", "tool"])
    m = {"role": role, "content": rnd.choice(WORDS)}
    r = rnd.random()
    if r < 0.15: m["content_type"] = rnd.choice(["image", "image_ref"])
    if r < 0.05: m["content"] = ""
    if rnd.random() < 0.05: m["is_placeholder"] = True
    if rnd.random() < 0.1: m["content"] = [{"type": "text", "text": "часть"}]
    return m
cases = {"alternate": [], "prepare": [], "trim": [], "budget": [], "prompt": []}
for _ in range(200):
    msgs = [rmsg() for _ in range(rnd.randint(0, 8))]
    sysm = rnd.choice([None, {"role": "system", "content": "SYS"}])
    cases["alternate"].append({"in": msgs, "system": sysm, "out": rm.ensure_alternating_roles(copy.deepcopy(msgs), sysm)})
for _ in range(200):
    msgs = [m for m in (rmsg() for _ in range(rnd.randint(0, 8))) if not isinstance(m["content"], list)]
    cases["prepare"].append({"in": msgs, "out": mp.prepare_model_messages(copy.deepcopy(msgs), False)})
for _ in range(200):
    msgs = [{"role": rnd.choice(["user", "assistant"]), "content": rnd.choice(WORDS[:6])} for _ in range(rnd.randint(0, 30))]
    if rnd.random() < 0.5: msgs.insert(0, {"role": "system", "content": "S " * rnd.randint(1, 150)})
    window = rnd.choice([512, 1024, 2048, 4096])
    mt = rnd.choice([0, 100, 4000])
    st = {"models": [{"id": "m", "context_window_size": window}], "max_tokens": mt}
    res, flag = cm.trim_messages_to_context_limit(copy.deepcopy(msgs), "m", st)
    cases["trim"].append({"in": msgs, "window": window, "max_tokens": mt, "out": res, "trimmed": flag})
for window in [256, 512, 1000, 4096, 32768, 200000]:
    for mt in [0, 100, 600, 5000, 1000000]:
        cases["budget"].append({"window": window, "max_tokens": mt, "out": cm._calculate_available_context({"models": [{"id": "m", "context_window_size": window}], "max_tokens": mt}, "m")})
prompts = ["", "   ", "Ты {{char}}, модель {{model_name}}. Пользователь {{user_name}} ({{user_id}}) в {{chat_type}} «{{chat_title}}» {{chat_id}}.",
           "{{ user_name }} и {{unknown}} и {{owner_name}}", "Без плейсхолдеров", "{{user}}{{user}}{{user_name}}"]
for p in prompts:
    for user in [None, {"first_name": "Аня", "telegram_id": 7}, {"first_name": "{{chat_id}}", "telegram_id": 8}]:
        for chat_title in [None, "Чат"]:
            cases["prompt"].append({"prompt": p, "user": user, "chat_title": chat_title,
                "out": pm.prepare_system_prompt(p, "qwen", user, -100, chat_type="group" if chat_title else "private", chat_title=chat_title, extra_placeholders={"owner_name": "Вет"})})
json.dump(cases, open(out, "w"), ensure_ascii=False, separators=(",", ":"))
print({k: len(v) for k, v in cases.items()})
