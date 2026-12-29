package dev.orbita.application;

import android.app.Activity;
import android.app.AppComponentFactory;
import android.app.Application;
import android.content.ContentProvider;
import android.content.Intent;

/** Both cold start and local navigation use the framework's actual constructor. */
public final class JournalFactory extends AppComponentFactory {
    private static Object original(Object object) {
        return object;
    }

    @Override public Application instantiateApplication(ClassLoader loader, String name)
            throws InstantiationException, IllegalAccessException, ClassNotFoundException {
        return (Application) original(super.instantiateApplication(loader, name));
    }

    @Override public ContentProvider instantiateProvider(ClassLoader loader, String name)
            throws InstantiationException, IllegalAccessException, ClassNotFoundException {
        return (ContentProvider) original(super.instantiateProvider(loader, name));
    }

    @Override public Activity instantiateActivity(ClassLoader loader, String name, Intent intent)
            throws InstantiationException, IllegalAccessException, ClassNotFoundException {
        return (Activity) original(super.instantiateActivity(loader, name, intent));
    }
}
