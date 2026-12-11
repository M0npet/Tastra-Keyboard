// SPDX-License-Identifier: GPL-3.0-or-later
// Writes crates/tastra-core/tests/data/qt-tastra.conf with QSettings, the way
// the Qt version stores its settings and learned words. Build and run:
//   g++ -std=c++17 -fPIC tools/qtsettings-fixture.cpp $(pkg-config --cflags --libs Qt6Core) -o /tmp/qtsettings-fixture
//   XDG_CONFIG_HOME=/tmp/fixture /tmp/qtsettings-fixture && cp /tmp/fixture/tastra/tastra.conf crates/tastra-core/tests/data/qt-tastra.conf
#include <QCoreApplication>
#include <QSettings>
#include <QVariantMap>

int main(int argc, char **argv)
{
    QCoreApplication app(argc, argv);
    app.setOrganizationName(QStringLiteral("tastra"));
    app.setApplicationName(QStringLiteral("tastra"));
    QSettings s;
    s.setValue("language", "ru");
    s.setValue("layoutVariant/de", "qwerty");
    s.setValue("enabledLanguages", QStringList{"en", "ru", "uk"});
    s.setValue("enabledLanguages1", QStringList{"de"});
    s.setValue("emptyList", QStringList{});
    s.setValue("keyScale", 1.15);
    s.setValue("longPressDelay", 420);
    s.setValue("glideEnabled", false);
    s.setValue("autocorrectEnabled", false);
    s.setValue("theme", "light");
    s.setValue("themeColor", "#00897b");
    s.setValue("themeImage", "file:///home/mk/Bilder/a, b.png");
    s.setValue("toolbarItems", QStringList{"clipboard", "emoji", "settings"});
    s.setValue("emoji/recent", QStringList{QString::fromUtf8("😀"), QString::fromUtf8("👍")});
    s.setValue("weird", "@at \"q\" ; x=y");
    s.setValue("path", "C:\\dir\\file\ttab\nline");
    s.setValue(QString::fromUtf8("unicodeKey/ключ"), "x");
    QVariantMap w;
    w.insert(QString::fromUtf8("привет"), 3);
    w.insert("hello", 12);
    w.insert("don't", 1);
    s.setValue("learning/ru/words", w);
    QVariantMap b;
    b.insert(QString::fromUtf8("я") + QChar(0x1f) + QString::fromUtf8("тебя"), 2);
    b.insert(QString::fromUtf8("как\tдела"), 5);
    s.setValue("learning/ru/bigrams", b);
    s.setValue("learning/ru/forgotten", QStringList{QString::fromUtf8("превет"), "x, y"});
    s.setValue("learning/ru/schema", 2);
    s.setValue("dictionary/ru", QStringList{QString::fromUtf8("Ольденбург")});
    QVariantMap e;                        // schema 1: counts are capped on import
    e.insert("a", 7);
    e.insert("b", qlonglong(5000000000));
    s.setValue("learning/en/words", e);
    QVariantMap ep;
    ep.insert(QString("good") + QChar(0x1f) + "morning", 4);
    s.setValue("learning/en/bigrams", ep);
    return 0;
}
