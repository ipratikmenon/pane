Pane for Linux (64-bit Intel and AMD)
=====================================

Needs GTK 4.12 or later and WebKitGTK 6.0 (2.44 or later):

  Debian 13, Ubuntu 24.04 or later:  sudo apt install libgtk-4-1 libwebkitgtk-6.0-4
  Fedora 40 or later:                sudo dnf install gtk4 webkitgtk6.0
  Arch:                              sudo pacman -S gtk4 webkitgtk-6.0
  openSUSE Tumbleweed:               sudo zypper install libgtk-4-1 libwebkitgtk-6_0-4

For video, also the GStreamer plugins: gstreamer1.0-plugins-good and gstreamer1.0-libav on Debian and
Ubuntu, gst-plugins-good and gst-libav on Arch.

Run it from here:

  ./pane
  ./pane --private            nothing from this window is kept
  ./pane --data FOLDER        another folder for bookmarks, history and cookies

Install it for yourself:

  mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/256x256/apps
  cp pane ~/.local/bin/
  cp pane.desktop ~/.local/share/applications/
  cp pane.png ~/.local/share/icons/hicolor/256x256/apps/

Ubuntu 24.04 and later stop programs without a profile from making a sandbox, and WebKit shows no page
without one. The .deb brings the profile. By hand (change the path in it if pane is not in /usr/bin):

  sudo cp apparmor /etc/apparmor.d/pane
  sudo apparmor_parser -r /etc/apparmor.d/pane

What Pane keeps is in ~/.local/share/pane.
