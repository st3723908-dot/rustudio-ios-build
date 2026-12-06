# Rustudio 0.10.2 iOS fixes

## Files / document import
- Open File and Insert Model start in Rustudio's local document list instead of the empty Files Recents screen.
- Browse Files opens Apple Files for iCloud Drive, Downloads, On My iPhone, and third-party File Providers.
- Provider-picked files are coordinated and staged in Documents/Imported with collision-safe names.
- Folder selections retain their security-scoped URL.

## Plugin ownership / toolbar
- Ownership has unknown, pending, confirmed-owned, and confirmed-not-owned states.
- A pending or failed Roblox ownership lookup is never interpreted as a negative ownership result.
- The toolbar shows Install for an account Roblox confirms already owns the plugin, even after the current listing price changes.
- Buy appears only after Roblox confirms the account is not an owner.
- Delayed responses from an older signed-in account are discarded.

Marketing version: 0.10.2
iOS build number: 3
