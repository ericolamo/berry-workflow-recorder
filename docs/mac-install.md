# Install Berry Workflow Recorder on a Mac

Use the Apple Silicon disk image on an M-series Mac, and the Intel disk image on an Intel Mac. The Mac needs macOS 12.3 or later. The app is not signed with an Apple Developer ID. That is expected. macOS should say it cannot verify the developer. It should not say the app is damaged. New installs save recordings to Movies → Berry Workflow Recorder unless you pick another folder.

## English

1. Open the `.dmg`.
2. Drag **Berry Workflow Recorder** into **Applications**. Do not run it from the disk image or from Downloads.
3. Open **Applications**. Right-click Berry Workflow Recorder and choose **Open**, then click **Open** again. On newer macOS, if that menu is missing, open **System Settings → Privacy & Security** and click **Open Anyway**.
4. If macOS still says the app is damaged, open Terminal and run:

   `xattr -cr "/Applications/Berry Workflow Recorder.app"`

   Then open the app again from Applications.
5. Press **Start**. Allow **Screen Recording** when macOS asks. This app does not record the microphone or the camera.
6. If the screen is black or the app says permission is missing: open **System Settings → Privacy & Security → Screen Recording**, turn Berry Workflow Recorder on, quit the app from its menu, and open it again.
7. After an update, if recording stays blocked, remove Berry Workflow Recorder from that Screen Recording list with the minus button, turn it on again, quit, and reopen.

## 繁體中文

Apple Silicon 請用 Apple Silicon 的磁碟映像檔，Intel Mac 請用 Intel 的磁碟映像檔。Mac 需要 macOS 12.3 或更新版本。新安裝的錄影預設存在「影片」→ Berry Workflow Recorder，除非你另選資料夾。

1. 打開 `.dmg`。
2. 把 **Berry Workflow Recorder** 拖進 **應用程式**。不要從磁碟映像檔或「下載項目」直接執行。
3. 打開 **應用程式**。對 Berry Workflow Recorder 按右鍵，選擇 **打開**，再按一次 **打開**。如果沒有這個選項，請到 **系統設定 → 隱私權與安全性**，按 **強制打開**。
4. 如果 macOS 仍說應用程式已損壞，請打開終端機並執行：

   `xattr -cr "/Applications/Berry Workflow Recorder.app"`

   然後再從「應用程式」打開。
5. 按 **開始**。macOS 詢問時，請允許 **螢幕錄製**。這個應用程式不會錄麥克風，也不會用相機。
6. 如果畫面是黑的，或應用程式說還沒有權限：打開 **系統設定 → 隱私權與安全性 → 螢幕錄製**，開啟 Berry Workflow Recorder，從選單結束應用程式，再重新打開。
7. 更新之後如果仍然不能錄：在螢幕錄製清單中選取 Berry Workflow Recorder，按減號移除，再重新打開開關，結束應用程式後再開一次。
