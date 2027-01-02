package dev.orbita.meridian;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

import java.util.Calendar;
import java.util.Date;
import java.util.Locale;
import java.util.TimeZone;

/** The same instant in three zones, using only public Android APIs. */
public final class MeridianActivity extends Activity {
    private final Date departure = new Date(1709249400000L);
    private Calendar selected;
    private TextView title;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        title = (TextView) findViewById(R.id.title);
        title.setText("Departure time");
    }

    public void show(View button) {
        TimeZone zone;
        if (button.getId() == R.id.utc) {
            zone = TimeZone.getTimeZone("UTC");
        } else if (button.getId() == R.id.nepal) {
            zone = TimeZone.getTimeZone("GMT+05:45");
        } else {
            zone = TimeZone.getDefault();
        }
        if (selected == null) {
            selected = Calendar.getInstance(zone, Locale.getDefault());
            selected.setTime(departure);
        } else {
            selected.setTimeZone(zone);
        }
        Date copy = selected.getTime();
        copy.setTime(-1L);
        if (!copy.before(departure) || departure.getTime() != selected.getTimeInMillis()) {
            title.setText("Date changed");
            return;
        }
        title.setText(selected.get(Calendar.YEAR) + "-" + (selected.get(Calendar.MONTH) + 1)
                + "-" + selected.get(Calendar.DAY_OF_MONTH) + "   "
                + selected.get(Calendar.HOUR_OF_DAY) + ":" + selected.get(Calendar.MINUTE));
    }
}
