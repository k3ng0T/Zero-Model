from http.server import HTTPServer, SimpleHTTPRequestHandler
import json
import os
import sys

SETTINGS_FILE = "settings.json"

# Читаем системный промпт из llm.py
def get_system_prompt():
    try:
        sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
        from llm import SYSTEM_PROMPT
        return SYSTEM_PROMPT.strip()
    except:
        return ""
def get_llm_name():
    try:
        sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
        from llm import assistant_name as LLM_NAME
        return LLM_NAME.strip()
    except:
        return "Kinny"
def get_user_config():
    try:
        sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
        from llm import about_user as USER_CONFIG
        return USER_CONFIG.strip()
    except:
        return ""
def get_user_name():
    try:
        sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
        from llm import user_name
        return user_name.strip()
    except:
        return ""
    
DEFAULT_SETTINGS = {
    "language": "en",
    "kinny_enabled": True,
    "hotkey_kinny": "CTRL+SHIFT+K",
    "hotkey_ptt": "CTRL+SHIFT+M",
    "dnd_enabled": False,
    "hotkey_dnd": "CTRL+SHIFT+D",
    "assistant_name": "Kinny",
    "user_name": "",
    "about_user": "",
    "system_prompt": get_system_prompt()
}

def load_settings():
    if os.path.exists(SETTINGS_FILE):
        with open(SETTINGS_FILE, "r", encoding="utf-8") as f:
            data = json.load(f)
            # если system_prompt пустой — берём из llm.py
            if not data.get("system_prompt"):
                data["system_prompt"] = get_system_prompt()
            # если assistant_name пустой — берём из llm.py
            if not data.get("assistant_name"):
                data["assistant_name"] = get_llm_name()
            if not data.get("user_name"):
                data["user_name"] = get_user_name()
            if not data.get("about_user"):
                data["about_user"] = get_user_config()
            return data
    return DEFAULT_SETTINGS.copy()

def save_settings(data):
    with open(SETTINGS_FILE, "w", encoding="utf-8") as f:
        json.dump(data, f, indent=2, ensure_ascii=False)

class Handler(SimpleHTTPRequestHandler):
    def do_OPTIONS(self):
        self.send_response(200)
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
        self.send_header("Access-Control-Allow-Headers", "Content-Type")
        self.end_headers()

    def do_POST(self):
        if self.path == "/save_settings":
            length = int(self.headers["Content-Length"])
            data = json.loads(self.rfile.read(length).decode("utf-8"))
            save_settings(data)
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Access-Control-Allow-Origin", "*")
            self.end_headers()
            self.wfile.write(b'{"ok": true}')

    def do_GET(self):
        if self.path == "/get_settings":
            settings = load_settings()
            body = json.dumps(settings, ensure_ascii=False).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Access-Control-Allow-Origin", "*")
            self.end_headers()
            self.wfile.write(body)
        else:
            super().do_GET()

    def log_message(self, format, *args):
        pass

if __name__ == "__main__":
    if not os.path.exists(SETTINGS_FILE):
        save_settings(DEFAULT_SETTINGS)
        print(f"Created {SETTINGS_FILE}")

    print("Settings server: http://localhost:8080/settings.html")
    HTTPServer(("", 8080), Handler).serve_forever()
