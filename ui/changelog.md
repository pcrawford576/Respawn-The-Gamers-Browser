# Respawn changelog

Write notes for the next build under "Unreleased" (one "- " line per change).
release.ps1 turns them into the new version's notes when you build.

## Unreleased

## 0.1.18 - 2027-01-01
- Keyboard: ← / → now switch accounts (tabs) by default, in place of Q / W. If you still had Q / W, they change to ← / → for you; keys you set yourself stay as they are.
- Keyboard: ↑ / ↓ switch clans, in the clan picker's order. Each clan opens on the account you were last on there (opening it if it's closed). Change either in Settings → Keyboard shortcuts.

## 0.1.17 - 2027-01-01
- Various changes

## 0.1.16 - 2026-12-30
- Total Battle chat notifications: when one of your accounts gets a private message, Windows shows a notification with the clan, account and message. Respawn's taskbar icon flashes, and so do the account's tab and its clan, until you go there. Click the notification to go straight to the account. Turn it off in Settings → Total Battle chat.

## 0.1.15 - 2026-12-29
- Added Alert System

## 0.1.14 - 2026-12-24
- Added new clan selection layout

## 0.1.13 - 2026-12-24
- Added some account management

## 0.1.12 - 2026-12-24
- Added 2 different modes to the clan and account selection

## 0.1.11 - 2026-12-24
- Fixes and improvements.

## 0.1.10 - 2026-12-23
- Clan picker (left of the tab strip): each clan now lists the accounts you have open in it, with a check mark on the one you're on. Pick an account to go straight to its tab. Saved accounts that aren't open yet are listed below them.

## 0.1.9 - 2026-12-21
- Troop Stack Calculator sidebar: each saved game account remembers the profiles it uses. Switch to an account's tab and its last profile opens at the top of the list, with the others it has used next (most recent first), then the rest.
- Rearranging the Troop Stack Calculator's cards works in the sidebar: press a card, move it, and let go where it goes (the page scrolls when you hold a card near the top or bottom).
- Drag and drop now works on web pages in tabs and sidebar panels (for example dragging files into Discord); it used to show a "not allowed" cursor.
- A one-time tip in the status bar shows how to pin Respawn to the taskbar (Windows only lets you pin it yourself). It isn't shown if Respawn is already pinned.
- Help (?) → About Respawn: shows the version you have installed and what's in it, with Check for updates and links to all releases.

## 0.1.8 - 2026-12-21
- New installer: Respawn Setup replaces the Windows installer. It installs into the same folder as before (%LOCALAPPDATA%\Respawn) and replaces the old copy in place, so your settings, saved accounts, logins and tabs stay right where they are. No admin rights needed. It adds a desktop icon and a Respawn folder in the Start menu (Respawn, Uninstall Respawn).
- Help (?) is now a menu: Take the tour, What's new, Check for updates… and Uninstall Respawn….
- Check for updates looks for a new version on GitHub, shows what's new, and with one click downloads it, closes Respawn, updates it and opens it again with your tabs.
- Uninstall Respawn (Help menu, Start menu > Respawn, or "Uninstall Respawn.exe" in Respawn's folder) can keep your saved accounts, logins and settings, so they're all back if you reinstall.
- If you tried the earlier test installer that moved everything into Respawn's folder, Setup moves your settings, accounts and logins back to AppData.
- Closing Respawn always ends it: it no longer stays running in the background with no window. Setup and updates close a stuck Respawn for you.
- Manage saved accounts: accounts with no clan now have a "Pick a clan…" box next to their name, which moves the account into that clan.
- Respawn is getting ready for the Microsoft Store: each release now also builds a Store package, and the privacy policy covers Clan Corner sign-in.

## 0.1.6 - 2026-12-12
- Tabs by clan: a clan picker at the left of the tab strip shows one clan's account tabs at a time (the clan of the tab you're on); the +number shows how many tabs the other clans have. Pick a clan to go to its accounts, or open a saved account that isn't open yet. Q / W switch tabs within the clan. "Show all tabs" in the picker shows everything again.
- The Clan Corner sidebar follows the account tab you're on: it switches to that account's clan, and the Dashboard shows that linked account.
- Right-click a tab → Save account… (was Rename tab…): name the account, put it in one of your Clan Corner clans and pair it with one of your linked game accounts. Already saved? It says Edit saved account… and you can change all of it.
- Accounts ▾ lists saved accounts grouped by clan. New Accounts ▾ → Manage saved accounts…: drag accounts to reorder them or move them to another clan, move clan groups up and down, re-pair linked accounts, rename and forget.
- Clan Corner in the left bar: sign in with your clancorner.com account (email, Google, Discord or Facebook) at the top, then open your clan's Dashboard, clan chat, Event Calendar or the Troop Stack Calculator beside the game.
- Sidebar panels can be made wider or narrower: drag the strip between the panel and the page. Each panel remembers its width.

## 0.1.5 - 2026-11-21
- The ad & tracker blocker now also blocks Google Tag Manager and Google Analytics (analytics.google.com).
- New auto clicker: press F11 to start left-clicking wherever your mouse is (works in any program), and F11 again to stop. Change the key in Settings → Keyboard shortcuts and the click speed in Settings → Auto clicker.

## 0.1.4 - 2026-11-08
- Esc no longer leaves full screen, so it's free for games. Press the full-screen key (F12 unless you changed it) again to leave.
- Added a Support Respawn (PayPal donation) link to the GitHub page.

## 0.1.3 - 2026-11-08
- New name: Respawn, The Gamers Browser, with the new logo and the tagline on the new-tab page and window title.
- Respawn is now open source (MIT license) and releases are built on GitHub, ready for free code signing through SignPath.
- Installer description no longer mentions picture-in-picture.

## 0.1.2 - 2026-11-08
- New green-glow Respawn logo for the app icon, installer, tab bar, new-tab page and Android launcher.
- Full-screen game view: press F12 (or the new Full screen button) to hide every bar so the game fills your screen. Esc also leaves full screen.
- Full-screen account badge: shows which account you're viewing; click it to switch to any saved account or open tab.
- Keyboard shortcuts can now be changed in Settings → Keyboard shortcuts, and they work inside games too.
- Screen capture & markup (camera button or Ctrl+Shift+X): pen, highlighter, lines, arrows, boxes, clouds, text, callouts, count markers, redact and crop.
- Markup snapping to corners, endpoints, midpoints and centres; Shift keeps lines horizontal or vertical.
- Discord: servers and channels stay in the Chat sidebar and the conversation opens in one tab. Right-click a server, channel or link → Open in new tab.
- DeepL translator for Discord chat: translations under foreign messages, Alt+T translates what you type. Add your DeepL key in Settings.
- Saved accounts: name a tab to keep its login, and reopen it from Accounts ▾ even after closing the tab.
- Version number shown in Settings, and these "What's new" notes after each update.
- Removed picture-in-picture.

## 0.1.0 - 2026-11-07
- First release of Respawn: a lightweight browser for gamers.
- Tabs that hibernate in the background so games stay loaded, with "Keep loaded" pins.
- Separate login per tab, so several tabs can play different accounts; rename tabs and drag to reorder them.
- Q / W to switch tabs, even inside games.
- Game Mode (Ctrl+Shift+G), ad & tracker blocker, gaming sidebar (Discord, Twitch, YouTube, Steam).
- Address-bar autofill from your history, tabs restored on restart, automatic reload after game crashes.
- Guided feature tour (? button).
