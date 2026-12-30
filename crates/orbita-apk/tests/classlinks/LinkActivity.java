package dev.orbita.classlinks;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

public final class LinkActivity extends Activity {
    private TextView title;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        title = (TextView) findViewById(R.id.title);
        title.setText("Choose an array");
    }

    public void checkBytes(View button) throws ClassNotFoundException {
        Class<?> type = getClassLoader().loadClass("dev.orbita.classlinks.Helper");
        boolean ok = type == Helper.class && Helper.empty(new byte[0]);
        title.setText(ok ? "No bytes" : "Wrong class");
    }

    public void checkInts(View button) throws ClassNotFoundException {
        Class<?> type = getClassLoader().loadClass("dev.orbita.classlinks.Helper");
        int[] values = new int[3];
        values[1] = 42;
        boolean ok = type == Helper.class && !Helper.empty(values) && values[1] == 42;
        title.setText(ok ? "Three integers" : "Wrong class");
    }
}
