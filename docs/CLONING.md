# Desktop drive cloning

The Clone drive tab creates a byte-for-byte copy of an external physical disk.
It can copy the Pi's bootable SD card even when the host OS cannot read its ext4
partition. It also copies Library content drives. Unlike the Pi's file-level
clone service, this desktop path copies the **entire source device** and does
not shrink partitions: the destination must be at least as large as the source.

1. Copy/run the downloader app from the computer, not from either disk being
   cloned. Finish all content transfers first.
2. Attach the source and a spare destination. Scan and check each device's model,
   capacity, serial/mount information, and device ID. System/internal disks and
   the selected Library content destination are protected.
3. Select the source/destination and type `ERASE ` followed by the exact displayed
   destination ID. The disk scan expires after five minutes and is single-use.
4. Approve the operating system's administrator prompt. Linux uses pkexec/PolicyKit;
   macOS uses its administrator dialog; Windows uses UAC.
5. A separate helper scans again, validates disk identities/protection, safely
   unmounts/locks both disks, rechecks identities, then opens device handles.
   It copies in bounded chunks, flushes, and reads the destination back to compare
   SHA-256 with the bytes copied from the source.
6. Wait for completion, then safely eject. Keep duplicate Library-labelled drives
   apart when booting the appliance. Reconnect a source disk to browse its files
   again after it was unmounted for cloning.

The normal webview stays unprivileged; administrator access is used by the disk
helper, which does not accept shell commands or arbitrary file destinations.
Progress/cancellation uses an authenticated loopback connection, not root-written
progress files in a user-writable directory. Native utilities are invoked with
fixed arguments and trusted system paths. Linux AppImage helpers re-enter through
AppRun so their bundled libraries remain available after privilege elevation.

Cancellation, unplugging, write errors, or power loss can leave an **incomplete
destination**. Never use that as a finished clone. The source is opened read-only.
Applications using a volume can prevent safe unmount/locking; close them and scan
again. A disk whose system/external identity cannot be established is not offered.
On Linux, the automatic external-disk policy accepts USB, MMC, or explicitly
removable media; hotplug capability alone does not make an internal SATA disk safe.
This is cloning, not secure data sanitization; it does not promise erasure of
old sectors outside the copied layout on a larger destination.

Tests exercise guards and UI confirmation using synthetic devices; no development
test erases a real drive. The platform-specific raw-device and privilege paths
require manual acceptance testing on spare hardware for each OS.
