package dev.orbita.context;

import android.app.Activity;
import android.content.Context;
import android.os.Bundle;
import android.widget.TextView;

public final class ContextActivity extends Activity {
    @Override public void onCreate(Bundle saved) {
        super.onCreate(saved);
        Context context = getApplicationContext();
        setTitle(context.getResources().getText(R.string.title));
        TextView text = new TextView(this);
        text.setText(context.getResources().getString(R.string.package_name, context.getPackageName()));
        setContentView(text);
    }
}
