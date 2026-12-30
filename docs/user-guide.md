# User guide

- [The popup](#the-popup)
- [Appearance](#appearance)
- [Uploading](#uploading)
- [Deleting uploads](#deleting-uploads)
- [The editor](#the-editor)
- [Text and translation](#text-and-translation)
- [Your files](#your-files)
- [Shortcuts and the PrtSc key](#shortcuts-and-the-prtsc-key)
- [Rules for single programs](#rules-for-single-programs)
- [Privacy](#privacy)
- [Common problems](#common-problems)

Click the tray icon to open the settings. Every page has a **Reset this page** button, and the search box finds options on all pages. A small **?** next to an option means there's an explanation: rest the mouse on it.

<img alt="The settings window, open at the list of uploads" src="images/panel.png" width="640">

## The popup

The popup shows up after each snip and waits 7 seconds for an answer. While your mouse is on it, the time stands still. To get rid of it sooner, click **×** or drag it off to the side, like a Windows notification. Dragging the picture itself drags the picture out, so you can drop it into a folder or a chat. Under **Popup**, **Dragging the picture** can make it swipe the popup away too, or do nothing.

<img alt="The popup while a snip uploads" src="images/popup-uploading.png" width="392">

Under **Popup** you can change its layout (Card, Compact or Large), position, size, buttons, timing, motion and sounds. Two sliders set how far it stays from the edge of the screen: one for the side, one for the top or bottom.

<img alt="The popup settings with a slider for each distance" src="images/panel-popup.png" width="640">

**Animation** decides how the popup comes and goes:

| Choice | What it does |
| --- | --- |
| Slide | Moves in from the top or bottom |
| Magnetic | Shoots out of the edge of the screen as a small drop, then snaps to its full size. It's pulled back into the edge when it leaves |
| Fade | Appears where it is |
| None | No movement |

With Magnetic you also get **Comes out of**. Choose an edge, or leave it at Nearest to use the one closest to the popup. **Animation speed** sets the pace.

With more than one screen, **Show on** decides where it appears:

| Choice | Where the popup shows |
| --- | --- |
| The display I snipped on | On the screen where you took the snip |
| Primary display | Always on Windows' main screen |

**Snipping Tool's own notification.** Windows shows one after each snip, so you'd see two. Hookshot can turn it off for you. It asks once when you first start it, and you can change it later under **Capture**.

## Appearance

Pick one of eight themes, or let Hookshot follow Windows. You can also change the accent colour, the blur behind windows and the corners.

### The smooth look

The smooth look is off at first. With it on, the popup, the menus and every window get blurred glass, round shapes, soft shadows and springy motion, like [smooth](https://github.com/fursonek/smooth). You don't need smooth for it. When you turn it off, your usual theme is back. Everything that's open turns from one look into the other while you watch, and you can switch back halfway.

<img alt="The Appearance page in the smooth look" src="images/panel-smooth.png" width="640">

If you do use smooth, **Match my smooth settings** takes the colours, glass, corners, font and motion from there. Hookshot reads smooth's settings file and never changes it. With that off, you set these yourself:

| Option | Choices |
| --- | --- |
| Theme | Like Windows, dark or light |
| Accent | From your wallpaper, from Windows or your own colour |
| Colour from the picture | The popup takes its accent from the snip it shows |
| Background | **Live** blurs what's behind, **Wallpaper** only shows your wallpaper, **Solid** has no glass |
| Tint, shadows, round corners | A slider for each |
| Border | Normal, off or clearer |
| Save power | Swaps live glass for the wallpaper and calms the motion. Always, never or when Windows saves power |
| Typeface | Any font on your PC |
| Animations | On, off or like Windows, springy or calm, at three speeds |
| Scroll long titles | Text that doesn't fit passes by instead of being cut off |
| Glow at the screen edge | A short light where the popup comes in |
| Magnify icons | They grow as the pointer comes near. You choose how much |
| Let icons hop | On a click, and when an upload is done |

Two more are at the end of the page: **Fly the snip into the popup** and **Move under the pointer**. In this look, a picture you drag out of the popup hangs on the pointer and tilts as you move it.

Live glass needs **Transparency effects** turned on in Windows. Without them the background is solid.

## Uploading

Choose the service under **Uploading**:

| Service | Account | How long it stays | Can Hookshot delete it? | Largest file |
| --- | --- | --- | --- | --- |
| kappalol | No | Until you delete it | Yes | 100 MB |
| Litterbox | No | 1 hour to 3 days | No, it expires | 1 GB |
| tmpfiles.org | No | 10 minutes to 2 days | No, it expires | 100 MB |
| Catbox | Optional | Until unused for 2 years | Only with your user hash | 200 MB |
| ImgBB | Free API key | Until you delete it, or a time you set | Not directly. It can expire by itself | 32 MB |
| Custom | Depends on your server | Depends on your server | No | 1 GB |

Each service has its own options:

| Service | Options |
| --- | --- |
| kappalol | Link domain, add the file type to the link, long links |
| Litterbox | How long to keep it, long links |
| tmpfiles.org | How long to keep it |
| Catbox | User hash, add uploads to an album |
| ImgBB | API key, whether the link opens the picture, a smaller version or its page |
| Custom | Address, file field, extra fields, header, where the links are in the reply |

These work with every service:

- **Share the file's original name.** Off by default, so the upload is called `image.png`.
- **Remove hidden photo data.** Takes out details such as the place and camera before uploading.
- **Reuse links.** Uploading the same picture again gives you the link you already have.
- **Check each new link.** Opens the link in the background and warns you if the picture doesn't show.
- **If it still fails.** Lets a second service step in. Your snip then goes there instead.

**Your own server.** Choose **Custom** if your server takes a file upload and answers with a link or with JSON. For JSON, write the path to the link, such as `data.url`.

## Deleting uploads

Under **Uploading**, **Delete uploads** sets a time for all new uploads. For a single one, use the arrow next to **Upload**, or the clock on the finished popup or in your list of uploads.

With kappalol and Catbox, Hookshot does the deleting itself. Your PC has to be on for that. If it was off when the time was up, the upload is deleted the next time Hookshot starts.

Hookshot needs its list of uploads for this. If you turn off **Remember upload history**, you can't delete a finished upload later.

## The editor

<img alt="The editor" src="images/editor.png" width="640">

Each tool has a letter. You can change the letters under **Editor**.

| Tool | Key | Tool | Key |
| --- | --- | --- | --- |
| Select and move | **V** | Box | **R** |
| Crop | **C** | Circle | **E** |
| Pen | **P** | Text | **T** |
| Highlighter | **H** | Numbered steps | **N** |
| Arrow | **A** | Blur | **B** |
| Line | **L** | Eraser | **X** |

| Keys | What they do |
| --- | --- |
| **Ctrl + Enter** or **Esc** | Finish. The popup then offers the edited picture |
| **Ctrl + C** | Copy the picture |
| **Ctrl + S** | Save it as a file |
| **Ctrl + U** | Upload it |
| **Ctrl + Z**, **Ctrl + Y** | Undo, redo |
| **1** to **8** | Pick a colour |
| **[** and **]** | Thinner or thicker lines |
| **Shift** while drawing | Straight lines, squares and circles |
| **Ctrl + 0**, **Ctrl + 1** | Fit the window, actual size |

To hide passwords or names, set the blur tool to **Cover**. Blurred or pixelated text can sometimes be worked out again.

## Text and translation

**Copy text** opens a preview with the text Windows found. Select it on the picture like in a document, or press **Copy all**. Windows reads the text on your PC, so this works offline.

<img alt="The text preview with the found text marked on the picture" src="images/reader.png" width="640">

Windows can read the languages you have installed. To add one, go to **Text and translation** and choose **Add a language**. It's a free add-on from Microsoft, and Windows asks for your permission.

Press **Translate** or **T** to see the translation on the picture. Press it again for the original. You can copy, save or upload the translated picture too.

| Service | Good to know |
| --- | --- |
| Google (default) | Works well with most languages. Hookshot uses a free address that Google doesn't officially offer, so it could stop working |
| MyMemory | Free, with a daily limit |
| DeepL | Needs your own key from a DeepL API account |

## Your files

Windows saves each snip in your Screenshots folder. Hookshot leaves that file alone, even when you edit the snip. Under **Files**, **After editing** can save the edited picture beside it or replace it.

You can also turn on a separate Hookshot folder for snips, edited, uploaded and translated pictures. It can sort them by kind, month or program, and you choose how files are named.

A snip on your clipboard pastes as a picture in chats and as a file in folders. That ends when a link takes its place. Press **Copy image** on the finished popup to get the picture back.

## Shortcuts and the PrtSc key

**PrtSc** opens the snipping overlay, the same as **Win + Shift + S**. Fullscreen games and videos keep the key for themselves. You can turn this off under **Capture**, or exclude single programs under **App rules**.

### PrtSc in Task Manager and other administrator programs

Windows doesn't pass on keys you press in a program that runs as administrator. While one is in front, Hookshot leaves PrtSc to Windows, which opens the same overlay on most PCs.

If PrtSc still does nothing there, install the **PrtSc helper** under **Capture**. It's a second, tiny copy of Hookshot in Program Files that starts with Windows and runs as administrator. It only listens for PrtSc while such a program is in front, and all it can do is tell Hookshot that you pressed it. Windows asks for your permission when you install or remove it. The same page shows whether it's running and can restart it.

Your Windows account has to be an administrator for this. **Win + Shift + S** works everywhere without the helper.

You can set your own shortcuts under **Shortcuts** for taking, uploading, editing, translating and pinning a snip, and more. None are set at first.

## Rules for single programs

Under **App rules**, choose what happens when you snip in a certain program: ask you, upload right away or do nothing.

## Privacy

- Pictures only go to the upload service you chose, and only when you upload. If you let a second service step in, they can go there too.
- For a translation, only the text is sent, and only to the service you chose. The picture stays on your PC.
- Reading text happens on your PC.
- Your settings and list of uploads are stored in `%APPDATA%\Hookshot`, or next to the program if you use the zip. Keys are encrypted for your Windows account.
- Hookshot asks GitHub whether there's a new version. You can turn that off under **General**. Nothing is installed by itself.
- Anyone with a link can open the picture. Keep long links on if that matters to you.

## Common problems

**I see two notifications after each snip.** Turn on **Capture → Use Hookshot instead**.

**No popup shows up.** Check that **Show a popup for each snip** is on under **Popup**, and that Hookshot isn't paused in the tray menu. The popup also stays away while a fullscreen program is open, unless you change that.

**PrtSc does nothing in some programs.** They probably run as administrator. See [PrtSc in Task Manager and other administrator programs](#prtsc-in-task-manager-and-other-administrator-programs).

**An upload fails.** Press **Try again** or **Other service**. Free services are sometimes down for a while. To switch without being asked, set **If it still fails** to another service.

**The text is wrong or missing.** Add the language of the text under **Text and translation**.

**A shortcut does nothing.** Another program may already use it. The **Shortcuts** page says so under the shortcut.

**I can't find Hookshot.** The tray icon may be hidden. Open Hookshot from the Start menu again.

Still stuck? Open the data folder under **General**, and add the last lines of `hookshot.log` to a [bug report](https://github.com/Sirye8/hookshot/issues). The log holds no links, keys or pictures.
