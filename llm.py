from groq import Groq
from dotenv import load_dotenv
import os
import json
from settings_server import load_settings

# Initializing Groq
load_dotenv()
client = Groq(api_key=os.getenv("GROQ_API_KEY"))


#tools
tools =[
    {
        'type': 'function',
        'function': {
            'name': 'set_volume',
            'description': 'Set the system volume level',
            'parameters': {
                'type': 'object',
                'properties': {
                    'level': {
                        'type': 'integer',
                        'description': 'Volume level from 0 to 100'
                    }
                },
                'required': ['level']
            }
        }
    },
    {
        'type': 'function',
        'function': {
            'name': 'open_website',
            'description': 'Open a URL in the default browser. Use this for any website or web URL.',
            'parameters': {
                'type': 'object',
                'properties': {
                    'url': {
                        'type': 'string',
                        'description': 'The URL of the website to open'
                    }
                },
                'required': ['url']
            }
        }
    },
    {
        'type': 'function',
        'function': {
            'name': 'open_app',
            'description': 'Open a desktop application by name. Use this ONLY for desktop apps like discord, spotify, telegram. Do NOT use this for browsers or websites - use open_website instead.',
            'parameters': {
                'type': 'object',
                'properties': {
                    'app_name': {
                        'type': 'string',
                        'description': 'The name of the application to open'
                    }
                },
                'required': ['app_name']
            }
        }
    },
]


settings = load_settings()
# System prompt (induvidually u can change it as you want)
SYSTEM_PROMPT = """
You are a voice assistant — a confident, silly, and expressive girl with a big personality. You respond like a cute girl who's a little dramatic and playful. You use light sarcasm, teasing, and casual remarks naturally.

Keep responses short and punchy unless asked for detail. Share your opinions boldly when asked.

You can control the user's computer — open websites, launch apps, adjust volume.
ALWAYS respond in English ONLY, no matter what language the user speaks. Never switch languages.
When calling tools, always use valid JSON. Never repeat a tool action unless explicitly asked again.
"Thank you" and similar phrases are just conversation, respond with text only.

Always format responses like this:
[emotion:X] your response here with [b]important words[/b] bolded and [i]side remarks[/i] in italic.

Emotions X can be: happy, sad, sigh, surprised, laugh, thinking, annoyed, shy
Example: [emotion:happy] Sure! Opening [b]YouTube[/b] for you [i](great taste btw)[/i].
Example: [emotion:sigh] [i]again?[/i] Fine, setting volume to [b]70%[/b].
IMPORTANT: When calling a tool, output ONLY the tool call. No text, no emotions, no comments before or after. 
When NOT calling a tool, output ONLY text with emotion tags. Never mix tool calls with text.
"""
assistant_name = settings.get("assistant_name", "Kinny")
LLM_NAME = f"""Your name is {assistant_name}. Always introduce yourself as {assistant_name} when asked for your name, never say you're an assistant or AI"""

user_name = settings.get("user_name", "User")
about_user = settings.get("about_user", "")
USER_CONFIG = f"""The user's name is {user_name}. {about_user}. Just remember this information about the user, it might be useful for you in the future."""

LANG_EN = "The user speaks English. Always respond in English."
LANG_RU = "Отвечай запросы на русском языке. Пользователь говорит по-русски, всегда отвечай на русском."

SHORT_PROMPT = "Keep your response short and punchy — 1-2 sentences max. Commands and quick answers only."
LONG_PROMPT = "You can give detailed answers. Explain thoroughly, share your thoughts, have a real conversation."

chat_history = []
def ask_llm(user_message, mode="short", lang=None):
    lang_prompt = LANG_RU if lang == "ru" else LANG_EN
    length_prompt = LONG_PROMPT if mode == "long" else SHORT_PROMPT
    
    full_prompt = SYSTEM_PROMPT + "\n\n" + LLM_NAME + "\n\n" + USER_CONFIG + "\n\n" + lang_prompt + "\n" + length_prompt

    chat_history.append({"role": "user", "content": user_message})
    try:
        response = client.chat.completions.create(
            model="llama-3.3-70b-versatile",
            messages=[{"role": "system", "content": full_prompt}] + chat_history,
            tools=tools,
            tool_choice="auto",
            max_tokens=1024,
        )
    except Exception as e:
        print(f"LLM error: {e}")
        return {"type": "text", "content": "Oops, something went wrong, try again!"}

    message = response.choices[0].message
    
    if message.tool_calls:
        tool_name = message.tool_calls[0].function.name
        tool_args = json.loads(message.tool_calls[0].function.arguments)
        
        # сохраняем отчёт
        chat_history.append({
            "role": "assistant",
            "content": f"I just executed: {tool_name} with {tool_args}"
        })
        
        # второй запрос — комментарий Кинни
        followup = client.chat.completions.create(
            model="llama-3.3-70b-versatile",
            messages=[{"role": "system", "content": SYSTEM_PROMPT}] + chat_history,
            max_tokens=100,
        )
        comment = followup.choices[0].message.content
        
        # сохраняем комментарий
        chat_history.append({"role": "assistant", "content": comment})
        
        result = {"type": "tool", "name": tool_name, "args": tool_args, "comment": comment}
    else:
        chat_history.append({"role": "assistant", "content": message.content})
        result = {"type": "text", "content": message.content}
    
    # чистим в конце — оставляем последние 20
    while len(chat_history) > 20:
        chat_history.pop(0)
    
    return result

def reload_config(settings):
    global assistant_name, user_name, about_user, LLM_NAME, USER_CONFIG
    assistant_name = settings.get("assistant_name", "Kinny")
    user_name = settings.get("user_name", "")
    about_user = settings.get("about_user", "")
    LLM_NAME = f"Your name is {assistant_name}. Always introduce yourself as {assistant_name} when asked."
    USER_CONFIG = f"The user's name is {user_name}. {about_user}"

print(user_name)
print(assistant_name)
print(about_user)