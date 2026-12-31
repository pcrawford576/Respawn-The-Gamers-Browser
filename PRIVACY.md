# Privacy

This program will not transfer any information to other networked systems unless specifically
requested by the user or the person installing or operating it.

Respawn is a web browser, so in practice:

- **Websites you open** receive what any browser sends them (your requests, cookies for that
  site, and so on). Respawn has no server or analytics of its own.
- **Searches** typed in the address bar go to the search engine you picked in Settings
  (DuckDuckGo by default), just like visiting that site.
- **Everything Respawn keeps stays on your computer**: settings, history and open tabs in
  `%APPDATA%\gg.respawn.browser`, logins and cookies for each account in
  `%LOCALAPPDATA%\gg.respawn.browser\accounts`, and screenshots in Pictures\Respawn.
  Removing those folders removes the data. (The Microsoft Store version keeps the same files in
  its own app folder, which Windows removes when you uninstall it.)
- **Clan Corner sign-in (optional):** only if you click **Sign in** in the left bar, you sign in
  to your Clan Corner account on clancorner.com (by email and password, Google, Discord or
  Facebook, on Clan Corner's own sign-in page). Respawn then keeps that sign-in on your computer,
  encrypted so only your Windows user can read it, and uses it to load your Clan Corner name,
  picture, clans and linked game accounts, and the Clan Corner pages you open in the left bar.
  Clan Corner's own [privacy policy](https://www.clancorner.com/privacy.html) covers what
  clancorner.com keeps. **Sign out** deletes the sign-in from your computer.
- **Saved accounts:** names you give your tabs, and which clan and linked game account each one
  goes with, are kept in your local settings, not sent anywhere.
- **Total Battle chat notifications:** Respawn reads the private messages the game receives in your
  open tabs, only to show them to you as Windows notifications (which Windows may keep in its
  notification center). Respawn doesn't save them or send them anywhere. You can turn this off in
  Settings.
- **DeepL translator (optional):** only if you add your own DeepL API key and use the Discord
  translator, the text being translated is sent to DeepL (api.deepl.com or api-free.deepl.com)
  under your DeepL account. Your key is stored only in your local settings.
- **Ad blocking** happens locally; no lists of visited sites are sent anywhere.
- **Microsoft WebView2**, the page engine built into Windows, may send diagnostic data to
  Microsoft according to your Windows privacy settings. If WebView2 is missing, the installer
  downloads it from Microsoft.
- Respawn does not check for updates or contact any server on its own. The only exception is
  Clan Corner, and only while you're signed in: Respawn checks with clancorner.com that you're
  still signed in and loads your clans. The Microsoft Store version is updated by the Store.
