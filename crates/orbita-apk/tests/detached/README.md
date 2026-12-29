# Detached layout fixture

Use the same JDK, Android SDK tools, r8.jar and apksig.jar as the other SDK fixtures. Set `TOOLS` to their directory. If `android.jar` already contains `org/xmlpull/v1/XmlPullParser.class`, skip the download.

Some Maven Android stubs omit XmlPullParser. javac needs it to resolve the overloads of LayoutInflater.inflate. The builder checks the size and SHA-256 before adding it to the javac classpath. D8 receives only the app class and the library stays outside the APK and the repository.

```sh
curl -fsS https://repo.maven.apache.org/maven2/xmlpull/xmlpull/1.1.3.1/xmlpull-1.1.3.1.jar \
    -o "$TOOLS/xmlpull-1.1.3.1.jar"
printf '%s  %s\n' 34e08ee62116071cbb69c0ed70d15a7a5b208d62798c59f2120bb8929324cb63 \
    "$TOOLS/xmlpull-1.1.3.1.jar" | sha256sum --check
```

From the repository root, rebuild with a fresh disposable signing key.

```sh
python3 scripts/build-android-example.py --tools "$TOOLS" --detached \
    --out crates/orbita-apk/tests/detached/Detached.apk
```

The activity creates two panels with identical IDs. It updates each independently and attaches the second one. A successful launch displays “New tree” and tapping the button changes it to “Pressed”.
