from llm import ask_llm, reload_config 
from tool import open_website, set_volume, open_app
from stt import wait_for_keyword, get_voice_input, record_while_held
from settings_server import load_settings
import socket
import subprocess
import keyboard
import time
import re
import os


def clean_for_overlay(text):
    # убираем emotion теги
    text = re.sub(r'\[emotion:[^\]]+\]', '', text)
    return text.strip()


def send_to_overlay(text):
    try:
        s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        s.connect(("127.0.0.1", 9999))
        s.sendall(text.encode("utf-8"))
        s.close()
    except:
        pass
    subprocess.Popen(["overlay/target/release/overlay.exe", text])

# Запускаем сервер настроек
subprocess.Popen(["python", "settings_server.py"])
time.sleep(0.5)

# Загружаем настройки
settings = load_settings()
reload_config(settings)

def lang_check():
    lang = settings.get("language", "en")
    if lang not in ["en", "ru"]:
        print(f"Unsupported language '{lang}' in settings.json. Defaulting to English.")
        return "en"
    return lang
    
def toggle_kinny():
    settings["kinny_enabled"] = not settings["kinny_enabled"]
    state = "ON" if settings["kinny_enabled"] else "OFF"
    print(f"Kinny: {state}")
    time.sleep(1)

def toggle_dnd():
    settings["dnd_enabled"] = not settings["dnd_enabled"]
    state = "ON" if settings["dnd_enabled"] else "OFF"
    print(f"DND: {state}")
    time.sleep(1)

kinny_hotkey = settings.get("hotkey_kinny").lower()
dnd_hotkey = settings.get("hotkey_dnd").lower()

keyboard.add_hotkey(kinny_hotkey, toggle_kinny)

keyboard.add_hotkey(dnd_hotkey, toggle_dnd)


last_mtime = os.path.getmtime("settings.json") if os.path.exists("settings.json") else 0

def check_settings():
    global settings, last_mtime, kinny_hotkey, dnd_hotkey
    if os.path.exists("settings.json"):
        mtime = os.path.getmtime("settings.json")
        if mtime != last_mtime:
            new_settings = load_settings()
            last_mtime = mtime

            new_kinny_hotkey = new_settings.get("hotkey_kinny").lower()
            new_dnd_hotkey = new_settings.get("hotkey_dnd").lower()

            if new_kinny_hotkey != kinny_hotkey:
                keyboard.remove_hotkey(kinny_hotkey)
                keyboard.add_hotkey(new_kinny_hotkey, toggle_kinny)
                kinny_hotkey = new_kinny_hotkey

            if new_dnd_hotkey != dnd_hotkey:
                keyboard.remove_hotkey(dnd_hotkey)
                keyboard.add_hotkey(new_dnd_hotkey, toggle_dnd)
                dnd_hotkey = new_dnd_hotkey

            settings = new_settings
            reload_config(settings)
            print("Settings reloaded")

            
while True:
    check_settings()
    
    # Берём актуальные значения из settings
    lang = lang_check()
    ptt_key = settings.get("hotkey_ptt").lower()
    dnd = settings.get("dnd_enabled", False)
    
    if not settings.get("kinny_enabled", True):
        time.sleep(1)
        trigger = None
        continue

    print(f"lang: {lang}")
    trigger = wait_for_keyword(ptt_key, dnd, on_tick=check_settings)

    if not settings.get("kinny_enabled", True):
        continue

    if trigger == "ptt":
        mode = "long"
        user_input = record_while_held(ptt_key, lang=lang)
    else:
        mode = "short"
        user_input = get_voice_input(lang=lang)

    if not user_input:
        continue

    
    response = ask_llm(user_input, mode=mode, lang=lang)
        # 4. Process the response
    if response["type"] == "tool":
        tool_name = response["name"]
        tool_args = response["args"]

        if tool_name == "open_website":
            result = open_website(tool_args["url"])
            print(result)
        elif tool_name == "set_volume":
            result = set_volume(tool_args["level"])
            print(result)
        elif tool_name == "open_app":
            result = open_app(tool_args["app_name"])
            print(result)
        print(f"Kinny: {response['comment']}")
        send_to_overlay(clean_for_overlay(response['comment']))
    else:
        print(f"Kinny: {response['content']}")
        send_to_overlay(clean_for_overlay(response['content']))