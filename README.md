# Hindsight

Schlankes Clipping-Programm für Linux. Im Hintergrund läuft ein Replay-Puffer; ein Tastendruck speichert die letzten Sekunden.

- **Ein-Tasten-Clipping:** F8 (änderbar), auch im Vollbild
- **Tonspuren pro Programm:** z. B. Spiel, Discord, Musik und Mikrofon getrennt
- **Übersicht** aller Clips mit Vorschau, Suche und Filter nach Spiel
- **Qualität:** Auflösung, Bildrate, Codec, Bitrate, Pufferlänge
- **Editor:** Anfang und Ende setzen, Spuren einzeln regeln, sofort und verlustfrei, neu kodiert oder unter 10 MB speichern

## Installieren

    ./install.sh            # nach ~/.local, ohne root
    ./install.sh --remove   # wieder entfernen

Benötigt: `gpu-screen-recorder` (ab 6.2, wegen `-ipc`), `ffmpeg`, `mpv` (libmpv), `gtk4`, `libadwaita`, zum Bauen `rust`.

## Tray

Der Hintergrunddienst zeigt auf Desktops mit StatusNotifierItem-Unterstützung ein Symbol an. Das Fenster kann geschlossen werden, während der Puffer weiterläuft. Ohne Tray funktioniert die Aufnahme ebenfalls.

| Symbol | Zustand |
|---|---|
| Roter Kreis | Aufnahme läuft |
| Graue Pause | Puffer ausgeschaltet |
| Blaue Punkte | Aufnahme startet |
| Gelbes Ausrufezeichen | Aufnahmefehler |

Ein Klick öffnet Hindsight. Das Kontextmenü zeigt die gepufferte Zeit und bietet Aktionen zum Speichern eines Clips, Ein- und Ausschalten des Puffers sowie Beenden des Dienstes. Bei ausgeschaltetem Puffer bleibt das Symbol sichtbar. Beim Beenden des Dienstes verschwindet es.

## Aufbau

| Teil | Aufgabe |
|---|---|
| `hindsight daemon` | Kleiner Dienst ohne GUI-Bibliotheken. Hält `gpu-screen-recorder` am Laufen, meldet die Taste bei Hyprland an, benennt und sortiert Clips. |
| `hindsight-gui` | GTK4-Oberfläche. Läuft nur, solange das Fenster offen ist. |

Bild und Ton nimmt `gpu-screen-recorder` direkt auf der GPU auf. Einstellungen: `~/.config/hindsight/config.toml`.

Die Taste wird zur Laufzeit angemeldet; die Hyprland-Config bleibt unberührt. Auf anderen Desktops eine eigene Tastenkombination auf `hindsight save` legen. `hindsight save 30` speichert nur die letzten 30 Sekunden.

## Tests

    cargo test              # schneidet echte Dateien mit ffmpeg und misst nach

## Lizenz

[GPL-3.0](LICENSE). Wer eine veränderte Version weitergibt, muss deren Quellcode unter derselben Lizenz offenlegen.
