import pvporcupine
import pyaudio
import struct
import os

PICOVOICE_KEY = "z+AnWEPC4N+ghac2Xrm0gMgYrRVKyFKRzFg0P5n6DOqS2uOVt6zkVA=="
keyword_path = "Kinny.ppn"

try:
    porcupine = pvporcupine.create(
        access_key=PICOVOICE_KEY,
        keyword_paths=[keyword_path]
    )
except Exception as e:
    print(f"Ошибка Picovoice: {e}")
    exit()

pa = pyaudio.PyAudio()
audio_stream = pa.open(
    rate=porcupine.sample_rate,
    channels=1,
    format=pyaudio.paInt16,
    input=True,
    frames_per_buffer=porcupine.frame_length
)

print("Waiting for 'Okay Kinny'...")

try:
    while True:
        pcm = audio_stream.read(porcupine.frame_length, exception_on_overflow=False)
        pcm_unpacked = struct.unpack_from("h" * porcupine.frame_length, pcm)
        keyword_index = porcupine.process(pcm_unpacked)

        if keyword_index >= 0:
            print("Heard 'Okay Kinny'!")
            os.system("python request_sender.py")  # Запускаем другой скрипт для записи и распознавания


finally:
    audio_stream.stop_stream()
    audio_stream.close()
    pa.terminate()
    porcupine.delete()
    print("Closed")