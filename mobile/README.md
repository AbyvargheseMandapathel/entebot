# KochuKunj for Android

Use your KochuKunj agents from your phone: see their chats, send messages, answer permission cards and stop every agent at once.
The agents keep running on your computer or Linux server; the phone only controls them.

## Run

```sh
flutter run            # on a connected phone or emulator
flutter build apk      # build/app/outputs/flutter-apk/app-release.apk
```

## Pair

1. On the computer, sign in to KochuKunj Remote: in the desktop app, Menu, then *Pair phone*. On a Linux server, run `kochukunj signin --email EMAIL`.
2. Show a pairing code: the same dialog on the desktop, or `kochukunj pair` on Linux.
3. In the app, scan the QR code or paste the `kochukunj://pair?…` link.

The link is end-to-end encrypted. It goes directly to the computer when it can, and otherwise through the relay; the
app bar shows which (Direct, Relay or Server). Removing the phone on the computer unpairs it here too.

## Push notifications
Put a Firebase project's `google-services.json` in `android/app/` to build with push notifications (see
[deploy/README.md](../deploy/README.md#push-notifications-optional)). Without it the app builds and runs with push off.
After pairing, the app asks for permission to notify (Android 13 and later) and registers with the account service.

## Tests

```sh
flutter test
```
