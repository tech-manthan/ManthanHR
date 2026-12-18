# ManthanHR mobile app (Flutter)

The phone app for recruiters and interviewers: home, candidates, pipeline,
schedule and joining a video interview. It talks to your own ManthanHR server,
and hides any tab whose feature flag is off for your company.

It has the Dart code only. Flutter makes the Android and iOS project folders
for you the first time, so they never fall out of date.

## First-time setup

You need the Flutter SDK (3.24 or newer). Then, in this `mobile` folder:

```
flutter create . --platforms=android,ios --org com.manthanhr --project-name manthanhr
flutter pub get
flutter test
```

`flutter create .` only adds the missing `android/` and `ios/` folders; it
keeps the code in `lib/`.

### App icon

Copy the icons from `design/brand/` into the platform folders, or add
`flutter_launcher_icons` and point it at `assets/mark.png`.

### Camera and microphone permissions (needed for video interviews)

Android, in `android/app/src/main/AndroidManifest.xml` inside `<manifest>`:

```xml
<uses-permission android:name="android.permission.INTERNET" />
<uses-permission android:name="android.permission.CAMERA" />
<uses-permission android:name="android.permission.RECORD_AUDIO" />
<uses-permission android:name="android.permission.MODIFY_AUDIO_SETTINGS" />
<uses-permission android:name="android.permission.BLUETOOTH_CONNECT" />
```

Also set `minSdkVersion 21` or higher in `android/app/build.gradle`.

iOS, in `ios/Runner/Info.plist`:

```xml
<key>NSCameraUsageDescription</key>
<string>ManthanHR uses the camera for video interviews.</string>
<key>NSMicrophoneUsageDescription</key>
<string>ManthanHR uses the microphone for video interviews.</string>
```

and `platform :ios, '13.0'` in `ios/Podfile`.

## Run

```
flutter run
```

On first start the app asks for your server address, for example
`https://hire.yourcompany.com`, and checks it answers before you sign in.

## Notes

- The sign-in token is kept in the phone's secure storage (Keychain or Keystore).
- Contacting a candidate opens your own mail, phone or WhatsApp app. The app
  never sends anything by itself.
- Video calls need a LiveKit server that your ManthanHR server is connected
  to. If the interview is recorded or transcribed, the app asks for your
  consent before you join, and you can say no and still join.
- This code has not been compiled yet in this repository's build; run
  `flutter analyze` after `flutter pub get` and fix any small API changes in
  newer package versions.
