import os
import webbrowser
import psutil
import subprocess
from pycaw.pycaw import AudioUtilities, IAudioEndpointVolume
from ctypes import cast, POINTER
from comtypes import CLSCTX_ALL

# Opening url in default browser
def open_website(url):
    webbrowser.open(url)
    return f"Opening website: {url}"

# Scanning for apps in the "apps" folder and opening them for open_app function
def scan_apps():
    apps = {}
    for app in os.listdir("apps"):
        if app.endswith(".lnk"):
            name = app.replace(".lnk", "").lower()
            full_path = os.path.join("apps", app)
            apps[name] = full_path
    return apps

# opening app by name
def open_app(app_name):
    apps = scan_apps()
    app_name = app_name.lower()
    if app_name in apps:
        os.startfile(apps[app_name])
        return f"Opening '{app_name}'..."
    else:
        return f"App '{app_name}' not found in 'apps' folder."
    



def set_volume(level):
    if 0 <= level <= 100:
        volume_value = int(level * 655.35)
        subprocess.run(["nircmd.exe", "setsysvolume", str(volume_value)])
        return f"Volume set to {level}%"
    else:
        return "Volume level must be between 0 and 100."