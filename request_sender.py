import sounddevice as sd
import soundfile as sf
import os
from groq import Groq

# ВАЖНО: Вставь сюда свой ключ от Groq
GROQ_API_KEY = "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"

# Инициализируем клиента Groq
client = Groq(api_key=GROQ_API_KEY)

def record_audio(filename="temp_audio.wav", duration=5, fs=16000):
    print(f"Recording ({duration} sec)...")
    
    # Записываем звук с дефолтного микрофона
    myrecording = sd.rec(int(duration * fs), samplerate=fs, channels=1, dtype='int16')
    sd.wait()  # Ждем окончания записи
    
    # Сохраняем во временный файл
    sf.write(filename, myrecording, fs)
    print("Sending audio to Groq for transcription...")
    return filename

def transcribe_audio(filename):
    # Открываем сохраненный файл и отправляем в Groq
    with open(filename, "rb") as file:
        transcription = client.audio.transcriptions.create(
            file=(filename, file.read()), # Сам файл
            model="whisper-large-v3",     # Используем самую умную модель
            language="ru",                # Указываем основной язык (он все равно поймет инглиш)
            response_format="text"        # Просим вернуть просто текст
        )
    return transcription

if __name__ == "__main__":
    # 1. Записываем голос
    audio_file = record_audio(duration=5) # Можешь поменять время записи
    
    # 2. Распознаем
    text = transcribe_audio(audio_file)
    
    # 3. Выводим результат
    print("\nHeard:", text)
    
    # Удаляем временный файл, чтобы не мусорить
    if os.path.exists(audio_file):
        os.remove(audio_file)