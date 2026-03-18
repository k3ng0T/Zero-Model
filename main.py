from llm import ask_llm
from tool import open_website, set_volume, open_app
from waiting_word import wait_for_keyword
from request_sender import get_voice_input
import socket
import subprocess
import time
import re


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


while True:
    # 1. Wait for the keyword "Okay Kinny"
    wait_for_keyword()
    
    # 2. Get voice input and transcribe it to text
    user_input = get_voice_input()

    # 3. Send the transcribed text to the LLM and get a response
    response = ask_llm(user_input)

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