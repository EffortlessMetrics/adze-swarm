// Dashboard JavaScript

const OUTCOMES = {
    builds: { label: '✅ Parser builds', className: 'status-full' },
    fails: { label: '❌ Fails', className: 'status-none' },
    not_tested: { label: '⏳ Not tested', className: 'status-in-progress' }
};

async function loadDashboardData() {
    try {
        const response = await fetch('data.json');
        const data = await response.json();
        updateDashboard(data);
    } catch (error) {
        console.error('Failed to load dashboard data:', error);
        showError('Failed to load dashboard data');
    }
}

function updateDashboard(data) {
    document.getElementById('tested-at').textContent = new Date(data.corpus_tested_at).toLocaleString();
    updateGrammarTable(data.grammar_status);
    updateCorpusResults(data.corpus_results);
}

function updateGrammarTable(grammarStatus) {
    const tbody = document.getElementById('grammar-tbody');
    tbody.innerHTML = '';

    grammarStatus.forEach(grammar => {
        const outcome = OUTCOMES[grammar.outcome];
        const row = document.createElement('tr');
        const cells = [
            [grammar.name, ''],
            [outcome.label, outcome.className],
            [`${grammar.steps_passed} of ${grammar.steps_total}`, ''],
            [grammar.issues.join('; '), '']
        ];
        cells.forEach(([text, className]) => {
            const cell = document.createElement('td');
            cell.textContent = text;
            cell.className = className;
            row.appendChild(cell);
        });
        tbody.appendChild(row);
    });
}

function updateCorpusResults(corpus) {
    document.getElementById('total-grammars').textContent = corpus.total_grammars;
    document.getElementById('passing-grammars').textContent = corpus.passing;
    document.getElementById('failing-grammars').textContent = corpus.failing;
    document.getElementById('not-tested-grammars').textContent = corpus.not_tested;
    document.getElementById('pass-rate').textContent = `${corpus.pass_rate.toFixed(1)}%`;
}

function showError(message) {
    const main = document.querySelector('main');
    main.innerHTML = `
        <div class="card">
            <h2>Error</h2>
            <p>${message}</p>
            <p>Please ensure the dashboard data file exists and is accessible.</p>
        </div>
    `;
}

// Load data when page loads
document.addEventListener('DOMContentLoaded', loadDashboardData);

// Refresh data every 5 minutes
setInterval(loadDashboardData, 5 * 60 * 1000);
