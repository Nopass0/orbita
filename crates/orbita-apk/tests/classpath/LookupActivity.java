package dev.orbita.classpath;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

public final class LookupActivity extends Activity {
    private TextView title;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        title = (TextView) findViewById(R.id.title);
        title.setText("Choose a class");
    }

    public void showHelper(View button) throws ClassNotFoundException {
        Class<?> type = getClassLoader().loadClass("dev.orbita.classpath.Helper");
        title.setText(type.getName());
    }

    public void showSelf(View button) throws ClassNotFoundException {
        Class<?> type = getClassLoader().loadClass("dev.orbita.classpath.LookupActivity");
        title.setText(type == LookupActivity.class ? type.getName() : "Wrong class");
    }
}
