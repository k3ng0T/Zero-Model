import sounddevice as sd
import soundfile as sf
import os
from groq import Groq
from dotenv import load_dotenv
import time

# Loading info from .env file
load_dotenv()
GROQ_API_KEY = os.getenv("GROQ_API_KEY")

# Initializing Groq 
client = Groq(api_key=GROQ_API_KEY)

def record_audio(filename="temp_audio.wav", duration=5, fs=16000):
    print(f"Recording ({duration} sec)...")
    
    # Recording mic
    myrecording = sd.rec(int(duration * fs), samplerate=fs, channels=1, dtype='int16')
    sd.wait()
    
    # Saving to file
    sf.write(filename, myrecording, fs)
    print("Sending audio to Groq for transcription...")
    return filename

def transcribe_audio(filename):
    # Reading the audio and sending to Groq
    with open(filename, "rb") as file:
        transcription = client.audio.transcriptions.create(
            file=(filename, file.read()), 
            model="whisper-large-v3",     
            language="en",               
            response_format="text"        
        )
    return transcription

def get_voice_input():
    # 1. Recording mic
    audio_file = record_audio(duration=5) 
    
    # 2. Transcribing audio 
    text = transcribe_audio(audio_file)
    
    # 3. Outputting the result
    print("\nHeard:", text)
    
    time.sleep(5)  # Adding a small delay before deleting the file
    
    # Deleting the temporary audio file
    if os.path.exists(audio_file):
        os.remove(audio_file)

    return text