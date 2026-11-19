import sys, json, random, itertools, os
sys.path.insert(0, sys.argv[1]); out = sys.argv[2]
import logging; logging.disable(logging.CRITICAL)
from bot.handlers.services import text_cleaner as tc, model_request_builder as mrb
import bot.handlers.services.model_client_manager as mcm
from utils import tokenizer as tk

rnd = random.Random(20261119)
ATOMS = ["Привет", "hello", " ", "\n", "\t", "<think>", "</think>", "мысль", "<tool_call>", "</tool_call>",
         "<tool_call name=\"x\">", "<function=fs__read>", "<parameter=path>", "/tmp/a", "</parameter>",
         "<|im_start|>", "<|end|>", "<|", "|>", "{", "}", "\"response\"", ":", "\"ok\"", ",", "\"x\": 1",
         "​", "­", "﻿", "\x07", "\x1f", " ", "‮", "\x85", "😀", "é", "²", "_",
         "```", "code", "`", "a-b", "—", "!", "?", "$", "+", "日本語", "١٢٣", "ǅ", "ß", "<THINK>", "</Tool_Call>",
         "<parameter=n>", "42", "true", "None", "[1,2]", "{\"k\":\"v\"}", "...", "…"]
def rand_text(n):
    return "".join(rnd.choice(ATOMS) for _ in range(n))

cases = {}
texts = [""," ","   \n", "{\"response\": \"Ответ\"}", "{\"response\": \"a\", \"b\": 1}", "{\"response\": 5}",
         "<think>x</think>Итог", "<tool_call>\n<function=fs__read>\n<parameter=path>/a</parameter>\n</tool_call>after",
         "...", "…", "​тест​"] + [rand_text(rnd.randint(1, 25)) for _ in range(400)]
cases["clean_response"] = [{"in": t, "out": tc.clean_response(t)} for t in texts]
cases["clean_hidden_characters"] = [{"in": t, "out": tc.clean_hidden_characters(t)} for t in texts if t]
cases["heuristic_tokens"] = [{"in": t, "out": tk._heuristic_token_count(t)} for t in texts if t]
cases["raw_tool_calls"] = [{"in": t, "calls": mcm._extract_raw_text_tool_calls(t), "stripped": mcm._strip_raw_tool_call_blocks(t)} for t in texts]

def coerce_cases():
    vals = ["", " ", "true", "TRUE", "false", "null", "None", "42", "4.5", "[1,2]", "{\"a\":1}", "text", "\"q\"", " 7 ", "1e3"]
    return [{"in": v, "out": mcm._coerce_raw_tool_argument(v)} for v in vals]
cases["coerce_arg"] = coerce_cases()

urls = ["https://api.openai.com/v1", "https://openrouter.ai/api/v1", "https://llm.chutes.ai/v1", "http://localhost:11434/v1",
        "http://127.0.0.1:1234/v1", "http://localhost:1234", "http://192.168.1.5:8000/v1", "http://10.0.0.1", "http://0.0.0.0:80",
        "https://example.com/v1", "http://example.com", "ftp://x", "", "localhost:1234", "http://[::1]:8080/v1", "https://LOCALHOST/v1",
        "http://172.16.0.1", "http://172.32.0.1", "http://169.254.1.1", "http://100.64.0.1", "https://api.anthropic.com"]
det = []
for u in urls:
    row = {"url": u}
    for api in ["openai", "anthropic"]:
        row["provider_" + api] = mcm._detect_provider(u, api)
    try: row["local"] = mcm._is_local_url(u)
    except ValueError: row["local"] = "error"
    det.append(row)
cases["provider"] = det

usages = [None, {}, {"prompt_tokens": 10, "completion_tokens": 5}, {"input_tokens": 7, "output_tokens": 3, "cache_read_input_tokens": 100, "cache_creation_input_tokens": 20},
          {"input_tokens": 7, "output_tokens": 3, "cache_read_input_tokens": None}, {"prompt_eval_count": 9, "eval_count": 4}, {"total_tokens": 50},
          {"prompt_tokens": 0, "completion_tokens": 0}, {"prompt_tokens": 1, "input_tokens": 99}]
cases["usage"] = [{"usage": u, "provider": p, "out": list(mcm._extract_usage_totals(u, p))} for u in usages for p in ["", "anthropic", "openai"]]

modes = ["default", "auto", "off", "minimal", "low", "medium", "high", "xhigh", "none", "bogus", None]
providers = ["auto", "openrouter", "openai_compatible", "anthropic_adaptive", "anthropic_budget", "bogus"]
bases = ["https://openrouter.ai/api/v1", "https://api.openai.com/v1", "http://localhost:1234/v1"]
req = []
msgs = [{"role": "user", "content": "hi"}]
combos = list(itertools.product(modes, providers, bases, [False, True], [0, 500, 2048], [0, 1024, 8000], [True, False]))
for mode, prov, base, anth, budget, mt, dis in rnd.sample(combos, 800):
    ms = {"base_url": base, "reasoning_provider": prov, "reasoning_budget_tokens": budget, "disable_sampling_for_reasoning": dis}
    if mode is not None: ms["reasoning_mode"] = mode
    st = {"max_tokens": mt, "temperature": 0.3, "top_p": 0.9, "presence_penalty": 0.1, "frequency_penalty": 0.2}
    p = mrb.build_model_request_params(model_id="m", messages=msgs, settings=st, model_settings=ms, is_anthropic=anth)
    p.pop("messages")
    req.append({"model": ms, "settings": st, "anthropic": anth, "out": p})
legacy = []
for en, eff in itertools.product([True, False], ["high", "none", "", None, "weird"]):
    ms = {"reasoning_enabled": en, "base_url": "https://api.openai.com/v1"}
    if eff is not None: ms["reasoning_effort"] = eff
    p = mrb.build_model_request_params(model_id="m", messages=msgs, settings={}, model_settings=ms, is_anthropic=False); p.pop("messages")
    legacy.append({"model": ms, "settings": {}, "anthropic": False, "out": p})
cases["request_params"] = req + legacy

conv_inputs = [
    [{"role": "system", "content": "S1"}, {"role": "system", "content": "S2"}, {"role": "user", "content": "q"}, {"role": "assistant", "content": "a"}],
    [{"role": "system", "content": ["not str"]}, {"role": "user", "content": [{"type": "text", "text": "look"}, {"type": "image_url", "image_url": {"url": "data:image/png;base64,QUJD"}}, {"type": "image_url", "image_url": {"url": "https://x/y.jpg"}}, {"type": "image_url", "image_url": {"url": "data:broken"}}]}],
    [{"role": "tool", "content": "r"}, {"role": "user", "content": 5}, {"role": "assistant", "content": [{"type": "tool_use", "id": "t1", "name": "a__b", "input": {}}]}, {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": "ok"}]}],
    [],
]
cases["anthropic_messages"] = [{"in": m, "out": list(mcm.AiohttpAnthropicClient._convert_messages_to_anthropic(m))} for m in conv_inputs]

count_inputs = [[], [{"role": "user", "content": "привет мир"}], [{"role": "system", "content": "S", "name": "bob"}, {"role": "user", "content": [{"type": "text", "text": "hi"}, {"type": "image_url", "image_url": {"url": "x"}}]}]]
cases["message_tokens"] = [{"in": m, "model": mid, "out": tk.count_message_tokens(m, model_id=mid)} for m in count_inputs for mid in [None, "gpt-3.5-turbo", "qwen"]]
json.dump(cases, open(out, "w"), ensure_ascii=False, separators=(",", ":"))
print({k: len(v) for k, v in cases.items()})
