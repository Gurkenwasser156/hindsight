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
| `hindsight daemon` | Kleiner Dienst ohne GUI-Bibliotheken. Hält `gpu-screen-recorder` am Laufen, verwaltet die Clip-Taste unter Hyprland, Niri, KDE Plasma und GNOME, benennt und sortiert Clips. |
| `hindsight-gui` | GTK4-Oberfläche. Läuft nur, solange das Fenster offen ist. |

Bild und Ton nimmt `gpu-screen-recorder` direkt auf der GPU auf. Einstellungen: `~/.config/hindsight/config.toml`.

## Clip-Taste

**Hyprland** meldet die Taste zur Laufzeit an. Die Hyprland-Konfiguration bleibt unberührt.

**Niri** benötigt eine Version mit optionalen Includes (getestet mit 26.04). Einmalig diese Zeile ganz oben in `~/.config/niri/config.kdl` einfügen und den Hindsight-Dienst starten oder neu starten. Bei abweichendem Pfad muss der Dienst `NIRI_CONFIG` kennen.

```kdl
include optional=true "hindsight-clip.kdl"
```

Eine freie Taste in Hindsight auswählen. Nach dem Schließen der Einstellungen aktualisiert der Dienst die separate Datei neben der Niri-Konfiguration. Niri lädt sie automatisch. Beim regulären Beenden des Dienstes wird die Datei entfernt. Die Hauptdatei bearbeitet Hindsight selbst nie. Zum Deaktivieren die Include-Zeile entfernen.

**KDE Plasma und GNOME** verwenden das [Global-Shortcuts-Portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.GlobalShortcuts.html). Dafür muss der Desktop das Portal bereitstellen (KDE mit `xdg-desktop-portal-kde` bzw. [GNOME ab 48](https://release.gnome.org/48/developers/index.html) mit `xdg-desktop-portal-gnome`). Beim ersten Start des Dienstes die Clip-Taste im Systemdialog bestätigen. Hindsight schlägt die konfigurierte Taste vor. Der Desktop verwaltet die tatsächliche Belegung.

Bei laufendem Dienst öffnet **Einstellungen → Allgemein → Clip-Taste** den Systemdialog, sofern das Portal diese Funktion unterstützt. Sonst die Belegung in den Systemeinstellungen ändern. Die Taste funktioniert auch bei geschlossenem Hindsight-Fenster. Clips landen unter KDE und GNOME im Unterordner `Desktop`, da Hindsight dort keine Fenstertitel abfragt.

**Andere Desktops** können eine eigene Tastenkombination für `hindsight save` verwenden. `hindsight save 30` speichert nur die letzten 30 Sekunden.

## Tests

    cargo test              # schneidet echte Dateien mit ffmpeg und misst nach

## Lizenz

[GPL-3.0](LICENSE). Wer eine veränderte Version weitergibt, muss deren Quellcode unter derselben Lizenz offenlegen.
