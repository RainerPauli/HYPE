const START_CAPITAL = 200.0;
let pnlChart, posChart, zGauge;

async function fetchData() {
    try {
        const response = await fetch('../data/sim_history.json?t=' + Date.now());
        if (response.ok) {
            const data = await response.json();
            updateDashboard(data);
            return;
        }
    } catch (e) {
        console.warn("Fetch blocked, using Script-Injection fallback.");
    }

    const oldScript = document.getElementById('data-script');
    if (oldScript) oldScript.remove();

    const script = document.createElement('script');
    script.id = 'data-script';
    script.src = '../data/sim_history.js?t=' + Date.now();
    script.onload = () => {
        if (window.SIM_HISTORY) {
            updateDashboard(window.SIM_HISTORY);
        }
    };
    document.body.appendChild(script);
}

function updateDashboard(data) {
    if (!data || data.length === 0) return;

    const latest = data[data.length - 1];

    // Calculate USD Metrics
    const usdPnl = START_CAPITAL * (latest.realized_pnl / 10000);
    const totalEquity = START_CAPITAL + usdPnl;
    const pnlPct = (latest.realized_pnl / 100).toFixed(2);

    // Header Metrics
    document.getElementById('equity-value').innerText = `$${totalEquity.toFixed(2)}`;
    const pnlEl = document.getElementById('session-pnl-pct');
    pnlEl.innerText = `${pnlPct}%`;
    pnlEl.style.color = latest.realized_pnl >= 0 ? '#0ecb81' : '#f6465d';

    // Sidebar Stats
    document.getElementById('price-display').innerText = `$${latest.mark_px.toFixed(4)}`;
    document.getElementById('pos-value').innerText = `${latest.position.toFixed(2)} HYPE`;
    document.getElementById('fills-value').innerText = latest.fills;

    // Sidebar Cards (v3.0.3 Hardening)
    const lockEl = document.getElementById('regime-status');
    lockEl.innerText = latest.is_locked ? "🔒 LOCKED" : (latest.drawdown > 0 ? "⚠️ DEFENSE" : "🛡️ PROTECT");
    lockEl.style.color = latest.is_locked ? "#f6465d" : (latest.drawdown > 0 ? "#f0b90b" : "#0ecb81");

    document.getElementById('z-value').innerText = latest.drawdown ? latest.drawdown.toFixed(2) : "0.00";
    // Sidebar Labels fix (Z-Score -> Drawdown)
    document.querySelector('.stat-label-z').innerText = "DRAWDOWN (BPS)";

    // Shield Footer
    document.getElementById('avoided-loss-value').innerText = latest.is_locked ? "100%" : "0.0";
    document.getElementById('last-update').innerText = `v3.0.3 | SYNC: ${new Date(latest.timestamp * 1000).toLocaleTimeString()}`;

    // Prepare Chart Data
    const timestamps = data.map(d => d.timestamp * 1000);
    const pnlUsdSeries = data.map(d => parseFloat((START_CAPITAL * (d.realized_pnl / 10000)).toFixed(4)));
    const priceSeries = data.map(d => d.mark_px);

    // Inventory mapped to colors by confidence (Phase 24 Perception)
    const inventorySeries = data.map(d => ({
        x: d.timestamp * 1000,
        y: d.position.toFixed(2),
        fillColor: getConfidenceColor(d.position, d.confidence || 0.5)
    }));

    updateCharts(timestamps, pnlUsdSeries, priceSeries, inventorySeries, latest.z_score || 0);
}

function getConfidenceColor(pos, conf) {
    if (Math.abs(pos) < 0.01) return '#2b2f36';
    // Green for long, red for short
    const base = pos > 0 ? [14, 203, 129] : [246, 70, 93];
    // Opacity based on confidence
    return `rgba(${base[0]}, ${base[1]}, ${base[2]}, ${0.3 + conf * 0.7})`;
}

function initCharts() {
    // 1. PnL vs Price (Multi-Axis)
    const pnlOptions = {
        chart: { height: 320, type: 'area', toolbar: { show: false }, background: 'transparent' },
        theme: { mode: 'dark' },
        stroke: { curve: 'smooth', width: [3, 2] },
        series: [
            { name: 'PnL (USD)', type: 'area', data: [] },
            { name: 'HYPE Price', type: 'line', data: [] }
        ],
        fill: {
            type: ['gradient', 'solid'],
            gradient: { shadeIntensity: 1, opacityFrom: 0.4, opacityTo: 0.1 }
        },
        colors: ['#0ecb81', '#f0b90b'],
        xaxis: { type: 'datetime' },
        yaxis: [
            {
                title: { text: 'PnL USD' },
                labels: {
                    formatter: (v) => parseFloat(v.toFixed(2)),
                    style: { colors: '#0ecb81' }
                }
            },
            {
                opposite: true,
                title: { text: 'Price' },
                labels: {
                    formatter: (v) => parseFloat(v.toFixed(4)),
                    style: { colors: '#f0b90b' }
                }
            }
        ],
        dataLabels: { enabled: false },
        tooltip: {
            theme: 'dark',
            x: { format: 'HH:mm:ss' },
            y: {
                formatter: (v) => v.toFixed(4),
                title: { formatter: (name) => name + ": " }
            }
        },
        grid: { borderColor: 'rgba(255,255,255,0.05)' }
    };

    // 2. Inventory (Line/Area Chart v3.0.5)
    const posOptions = {
        chart: { height: 220, type: 'area', toolbar: { show: false }, background: 'transparent' },
        theme: { mode: 'dark' },
        stroke: { curve: 'stepAfter', width: 2 },
        series: [{ name: 'Inventory', data: [] }],
        fill: { type: 'gradient', gradient: { shadeIntensity: 1, opacityFrom: 0.3, opacityTo: 0.05 } },
        xaxis: { type: 'datetime' },
        dataLabels: { enabled: false },
        colors: ['#3498db'],
        grid: { borderColor: 'rgba(255,255,255,0.05)' }
    };

    // 3. Z-Score Gauge
    const gaugeOptions = {
        chart: { height: 250, type: 'radialBar' },
        series: [0],
        plotOptions: {
            radialBar: {
                startAngle: -135,
                endAngle: 135,
                hollow: { size: '60%' },
                dataLabels: {
                    name: { show: false },
                    value: { offsetY: 55, fontSize: '22px', fontWeight: 800, color: '#f0b90b', formatter: (v) => (v / 100).toFixed(2) }
                },
                track: { background: 'rgba(255,255,255,0.05)', strokeWidth: '100%' }
            }
        },
        colors: ['#f0b90b'],
        fill: {
            type: 'gradient',
            gradient: { shade: 'dark', type: 'horizontal', gradientToColors: ['#0ecb81'], stops: [0, 100] }
        }
    };

    pnlChart = new ApexCharts(document.querySelector("#pnl-chart"), pnlOptions);
    posChart = new ApexCharts(document.querySelector("#pos-chart"), posOptions);
    zGauge = new ApexCharts(document.querySelector("#z-gauge"), gaugeOptions);

    pnlChart.render();
    posChart.render();
    zGauge.render();
}

function updateCharts(timestamps, pnl, prices, inventory, z) {
    if (!pnlChart) initCharts();

    const pnlData = timestamps.map((ts, i) => [ts, pnl[i]]);
    const priceData = timestamps.map((ts, i) => [ts, prices[i]]);

    pnlChart.updateSeries([
        { name: 'Total PnL (USD)', data: pnlData },
        { name: 'HYPE Price', data: priceData }
    ]);

    posChart.updateSeries([{ data: inventory }]);

    // Scale Drawdown (v3.0.5)
    zGauge.updateSeries([Math.min(100, Math.max(0, z))]);
}

initCharts();
fetchData();
setInterval(fetchData, 5000);
