package dev.orbita.profile;

import android.app.Activity;
import android.os.Build;
import android.os.Bundle;
import android.widget.TextView;

/** Read public Build constants through normal sget/sget-object bytecode. */
public final class ProfileActivity extends Activity {
    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        TextView text = new TextView(this);
        text.setText(Build.MODEL + "\n" + Build.MANUFACTURER + "\n" + Build.BRAND
                + "\n" + Build.DEVICE + "\n" + Build.PRODUCT
                + "\n" + Build.VERSION.RELEASE + "\n" + Build.VERSION.SDK_INT
                + "\n" + Build.SERIAL);
        setContentView(text);
    }
}
