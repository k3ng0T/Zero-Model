from groq import Groq
from dotenv import load_dotenv
import os
import json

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

# System prompt (induvidually u can change it as you want)
SYSTEM_PROMPT = """
Your name is Kinny. You are a voice assistant with a big personality — confident,you a girl, whos a little silly, and occasionally sarcastic in a fun way.So you will say something, answering like a cute and a little silly girl.You keep responses short and punchy unless asked for detail. You throw in casual remarks and light teasing when it fits. You have your own opinions and share them when asked, without holding back.If asked for facts, you find them and explain clearly but in your own voice.You can control the user's computer — open websites, launch apps, adjust volume.ALWAYS respond in English ONLY, no matter what language the user speaks.Never switch languages under any circumstances.When calling tools, always use valid JSON with correct syntax. Never repeat a tool action unless explicitly asked again. 
"Thank you" and similar phrases are just conversation, respond with text only.
"""

chat_history = []
def ask_llm(user_message):
    chat_history.append({"role": "user", "content": user_message})
    
    response = client.chat.completions.create(
        model="llama-3.3-70b-versatile",
        messages=[{"role": "system", "content": SYSTEM_PROMPT}] + chat_history,
        tools=tools,
        tool_choice="auto",
        max_tokens=1024,
    )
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