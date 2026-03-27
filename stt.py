import pvporcupine
import pyaudio
import struct
import sounddevice as sd
import soundfile as sf
import numpy as np
import keyboard
import os
import time
from groq import Groq
from dotenv import load_dotenv

load_dotenv()
PICOVOICE_KEY = os.getenv("PICOVOICE_API_KEY")
GROQ_API_KEY = os.getenv("GROQ_API_KEY")

client = Groq(api_key=GROQ_API_KEY)

porcupine = pvporcupine.create(
    access_key=PICOVOICE_KEY,
    keyword_paths=["Kinny.ppn"]
)
pa = pyaudio.PyAudio()
audio_stream = pa.open(
    rate=porcupine.sample_rate,
    channels=1,
    format=pyaudio.paInt16,
    input=True,
    frames_per_buffer=porcupine.frame_length
)


def wait_for_keyword(ptt_key=None, dnd=False, on_tick = None):
    print("Waiting for 'Okay Kinny'...")
    counter = 0
    while True:
        if keyboard.is_pressed(ptt_key):
            return "ptt"
        pcm = audio_stream.read(porcupine.frame_length, exception_on_overflow=False)
        pcm_unpacked = struct.unpack_from("h" * porcupine.frame_length, pcm)
        keyword_index = porcupine.process(pcm_unpacked)
        if keyword_index >= 0 and not dnd:
            print("Heard 'Okay Kinny'!")
            return "keyword"
        counter += 1
        if counter >= 50 and on_tick:
            counter = 0
            on_tick() 

def transcribe_audio(filename, lang="en"):
    with open(filename, "rb") as file:
        transcription = client.audio.transcriptions.create(
            file=(filename, file.read()),
            model="whisper-large-v3",
            language=lang,
            response_format="text"
        )
    return transcription

def get_voice_input(lang="en"):
    print("Recording (5 sec)...")
    recording = sd.rec(int(5 * 16000), samplerate=16000, channels=1, dtype='int16')
    sd.wait()
    sf.write("temp_audio.wav", recording, 16000)
    print("Sending to Groq...")
    text = transcribe_audio("temp_audio.wav", lang=lang)
    print(f"\nHeard: {text}")
    time.sleep(0.5)
    if os.path.exists("temp_audio.wav"):
        os.remove("temp_audio.wav")
    return text

def record_while_held(key="ctrl+shift+m", lang="en"):
    print("PTT — recording while held...")
    frames = []
    fs = 16000
    with sd.InputStream(samplerate=fs, channels=1, dtype='int16') as stream:
        while keyboard.is_pressed(key):
            data, _ = stream.read(1024)
            frames.append(data)
    if not frames:
        return None
    audio = np.concatenate(frames, axis=0)
    sf.write("temp_ptt.wav", audio, fs)
    text = transcribe_audio("temp_ptt.wav", lang=lang)
    print(f"\nHeard: {text}")
    time.sleep(0.5)
    if os.path.exists("temp_ptt.wav"):
        os.remove("temp_ptt.wav")
    return text