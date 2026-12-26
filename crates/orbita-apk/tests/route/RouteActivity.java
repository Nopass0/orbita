package dev.orbita.route;

import android.app.Activity;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkInfo;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

/** An offline-capable status screen. It has no INTERNET permission. */
public final class RouteActivity extends Activity implements View.OnClickListener {
    private TextView label;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        label = new TextView(this);
        Button refresh = new Button(this);
        refresh.setText("Refresh");
        refresh.setOnClickListener(this);
        column.addView(label);
        column.addView(refresh);
        setContentView(column);
        showRoute();
    }

    @Override public void onClick(View button) {
        showRoute();
    }

    private void showRoute() {
        if (checkSelfPermission("android.permission.ACCESS_NETWORK_STATE") != 0) {
            label.setText("No permission");
            return;
        }
        ConnectivityManager cm = (ConnectivityManager) getSystemService(CONNECTIVITY_SERVICE);
        NetworkInfo info = cm.getActiveNetworkInfo();
        Network network = getSystemService(ConnectivityManager.class).getActiveNetwork();
        if (info == null || network == null || !info.isConnected()) {
            label.setText("Offline");
            return;
        }
        NetworkCapabilities caps = cm.getNetworkCapabilities(network);
        if (caps == null || !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)) {
            label.setText("No route");
            return;
        }
        if (caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) {
            label.setText("Default route: VPN");
        } else if (caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) {
            label.setText("Default route: Ethernet");
        } else {
            label.setText("Other transport");
        }
    }
}
