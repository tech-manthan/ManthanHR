# ManthanHR mobile app (Flutter)

The phone app for recruiters and interviewers: home, candidates, pipeline,
schedule and joining a video interview. It talks to your own ManthanHR server,
and hides any tab whose feature flag is off for your company.

The Android and iOS project folders are included, with camera and
microphone permissions already set.

## Build and run

You need the Flutter SDK (3.50 or newer). In this `mobile` folder:

```
flutter pub get
flutter analyze
flutter test
flutter run                      # on a connected phone or emulator
flutter build apk --release      # Android (needs the Android SDK)
flutter build ipa                # iOS (needs a Mac with Xcode)
```

On first start the app asks for your server address, for example
`https://hire.yourcompany.com`, and checks it answers before you sign in.

### App icon

Copy the icons from `design/brand/` into the platform folders, or add
`flutter_launcher_icons` and point it at `assets/mark.png`.

## What was checked

- `flutter analyze`: no issues, on Flutter 3.50.3.
- `flutter test`: 6 tests pass (display helpers, which links may be opened,
  and when plain http is allowed).
- The whole app compiles (checked with a release web build).
- Not checked yet: an Android or iOS build on a real phone, and a video call
  in the app. The review machine had no Android SDK, and iOS builds need a Mac.

## Safety

- The sign-in token is kept in the phone's secure storage (Keychain or
  Keystore), and Android backups are turned off so it isn't copied off the
  phone.
- The app refuses a plain `http://` server address unless it is this phone, a
  private network (10.x, 192.168.x, 172.16 to 31.x) or a `.local` name.
  Android and iOS also block plain http by default, so use https for a real
  server.
- Requests never follow redirects, so the token can't be carried to another
  address.
- A candidate's profile link is only opened if it is a plain web link.
- Contacting a candidate opens your own mail, phone or WhatsApp app. The app
  never sends anything by itself.
- Video calls need a LiveKit server that your ManthanHR server is connected
  to. If the interview is recorded or transcribed, the app asks for your
  consent before you join, and you can say no and still join.
