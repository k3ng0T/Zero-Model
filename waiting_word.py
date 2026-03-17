import pvporcupine
import pyaudio
import struct
import os
from dotenv import load_dotenv

load_dotenv()
PICOVOICE_KEY = os.getenv("PICOVOICE_API_KEY")
keyword_path = "Kinny.ppn"

# Инициализация — выполняется один раз при импорте
porcupine = pvporcupine.create(
    access_key=PICOVOICE_KEY,
    keyword_paths=[keyword_path]
)
pa = pyaudio.PyAudio()
audio_stream = pa.open(
    rate=porcupine.sample_rate,
    channels=1,
    format=pyaudio.paInt16,
    input=True,
    frames_per_buffer=porcupine.frame_length
)

# For main.py
def wait_for_keyword():
    print("Waiting for 'Okay Kinny'...")
    while True:
        pcm = audio_stream.read(porcupine.frame_length, exception_on_overflow=False)
        pcm_unpacked = struct.unpack_from("h" * porcupine.frame_length, pcm)
        keyword_index = porcupine.process(pcm_unpacked)
        if keyword_index >= 0:
            print("Heard 'Okay Kinny'!")
            return True 