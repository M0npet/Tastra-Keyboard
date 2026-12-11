// SPDX-License-Identifier: GPL-3.0-or-later
//
// Answers the cases written by `cargo run -p tastra-core --example parity`
// with the Qt version's lexicon, in the same format, so that `diff` shows
// where the Rust port differs. See README.md.
#include <QCoreApplication>
#include <QFile>
#include <QHash>
#include <QPointF>
#include <QSettings>
#include <QStandardPaths>
#include <QTextStream>
#include "core/locallexicon.h"
using Tastra::LocalLexicon;
static QStringList rows(const QString &l) {
    if (l == "de") return {QStringLiteral("qwertzuiopü"), QStringLiteral("asdfghjklöä"), QStringLiteral("yxcvbnm")};
    if (l == "uk") return {QStringLiteral("йцукенгшщзхї"), QStringLiteral("фівапролджє"), QStringLiteral("ячсмитьбю")};
    if (l == "ru") return {QStringLiteral("йцукенгшщзхъ"), QStringLiteral("фывапролджэ"), QStringLiteral("ячсмитьбю")};
    return {QStringLiteral("qwertyuiop"), QStringLiteral("asdfghjkl"), QStringLiteral("zxcvbnm")};
}
static QVector<QPointF> points(const QString &text) {
    QVector<QPointF> out;
    for (const QString &p : text.split(';', Qt::SkipEmptyParts)) { const auto xy = p.split(','); out.append(QPointF(xy[0].toDouble(), xy[1].toDouble())); }
    return out;
}
int main(int argc, char **argv) {
    QCoreApplication app(argc, argv);
    QStandardPaths::setTestModeEnabled(true);
    QCoreApplication::setOrganizationName("TastraProbe"); QCoreApplication::setApplicationName("probe");
    QSettings().clear();
    const QString repo = qEnvironmentVariable("PROBE_REPO", QStringLiteral(".."));
    const QString dictionaries = qEnvironmentVariable("PROBE_DICTIONARIES");
    LocalLexicon::setDictionarySearchPaths({dictionaries.isEmpty() ? repo + "/tests/data/empty" : dictionaries});
    LocalLexicon::setFrequencySearchPaths({repo + "/data/frequency"});
    LocalLexicon::setBlocklistSearchPaths({repo + "/data/blocklist"});
    LocalLexicon::setBigramSearchPaths({!dictionaries.isEmpty() ? repo + "/data/bigrams" : repo + "/tests/data/empty"});
    LocalLexicon::setUserDictionaryFile(repo + "/tests/data/empty/none.txt");
    QFile in(argv[1]); in.open(QIODevice::ReadOnly);
    QTextStream stream(&in); QTextStream out(stdout);
    LocalLexicon lexicon; QString language;
    while (!stream.atEnd()) {
        const QStringList f = stream.readLine().split('\t');
        if (f.size() < 4) continue;
        if (f[1] != language) { language = f[1]; lexicon.setLanguage(language); lexicon.waitForDictionary(60000); lexicon.setKeyboardRows(rows(language)); }
        if (f[0] == "G") {
            QHash<QChar, QPointF> centres;
            for (const QString &c : f[4].split(';', Qt::SkipEmptyParts)) { const auto p = c.split(','); centres.insert(p[0].at(0), QPointF(p[1].toDouble(), p[2].toDouble())); }
            out << f[2] << '\t' << lexicon.decodeGlidePathCandidates(points(f[3]), centres, 80.0, QString(), 4).join(',') << '\n';
        } else if (f[0] == "C") {
            QVector<QPointF> offsets = points(f[4]);
            lexicon.setTouchOffsets(offsets);
            out << f[2] << '\t' << lexicon.bestCorrection(f[2], f[3]) << '\t' << lexicon.correctionPreview(f[2], f[3]) << '\t' << lexicon.suggestions(f[2], f[3], 3).join(',') << '\n';
        } else if (f[0] == "N") {
            out << f[2] << '\t' << lexicon.nextWords(f[2], 3).join(',') << '\n';
        }
    }
    return 0;
}
