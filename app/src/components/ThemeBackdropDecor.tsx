import { memo } from "react";
import type { ThemeSkin } from "../lib/types";

/**
 * 全屏主题氛围元素装饰层：为每套皮肤提供对应的矢量场景与动态感元素点缀
 * - 海洋：层叠海浪与气泡
 * - 枫叶：飘落红枫与暖光
 * - 雨林：热带叶片与细雨
 * - 星空：繁星、星轨、弯月与流星
 * - 沙漠：沙丘、流动风沙与落日
 * - 樱雾：飘落樱花瓣与柔光
 * - 赛博夜景：霓虹城市天际线、透视网格与电光束
 * - 白皑雪山：雪峰剪影、冰川折面与飘落雪花
 * - 竞速赛车：Tesla Model 3 Performance 赛道流光壁纸
 * - SpaceX：火箭发射尾焰、地球弧线与星链卫星轨道
 * - 极简：克制几何光弧
 */
export const ThemeBackdropDecor = memo(function ThemeBackdropDecor({
  skin,
}: {
  skin: ThemeSkin;
}) {
  return (
    <div
      className="pointer-events-none fixed inset-0 -z-20 overflow-hidden select-none"
      aria-hidden="true"
    >
      {skin === "ocean" && <OceanDecor />}
      {skin === "maple" && <MapleDecor />}
      {skin === "rainforest" && <RainforestDecor />}
      {skin === "starry" && <StarryDecor />}
      {skin === "desert" && <DesertDecor />}
      {skin === "sakura" && <SakuraDecor />}
      {skin === "cyberpunk" && <CyberpunkDecor />}
      {skin === "snow_mountain" && <SnowMountainDecor />}
      {skin === "racing" && <RacingDecor />}
      {skin === "spacex" && <SpaceXDecor />}
      {skin === "classic" && <ClassicDecor />}
    </div>
  );
});

/**
 * 侧边栏内的精致主题点缀：即使卡片不透明度调高，侧边栏仍保有清晰的主题识别元素
 */
export const SidebarSkinAccent = memo(function SidebarSkinAccent({
  skin,
}: {
  skin: ThemeSkin;
}) {
  return (
    <div
      className="pointer-events-none absolute inset-0 overflow-hidden rounded-xl opacity-85"
      aria-hidden="true"
    >
      {skin === "ocean" && (
        <svg viewBox="0 0 260 640" className="h-full w-full" preserveAspectRatio="none">
          <path
            d="M0 535 Q65 505 130 530 T260 520 L260 640 L0 640 Z"
            fill="rgba(186,230,253,0.14)"
          />
          <path
            d="M0 568 Q75 542 150 568 T260 560 L260 640 L0 640 Z"
            fill="rgba(56,189,248,0.16)"
          />
          <circle cx="48" cy="480" r="4" fill="rgba(224,242,254,0.28)" />
          <circle cx="210" cy="450" r="6" fill="rgba(224,242,254,0.2)" />
          <circle cx="195" cy="120" r="3" fill="rgba(224,242,254,0.24)" />
        </svg>
      )}
      {skin === "maple" && (
        <svg viewBox="0 0 260 640" className="h-full w-full" preserveAspectRatio="xMidYMid slice">
          <g fill="rgba(254,215,170,0.22)">
            <path
              transform="translate(185 88) rotate(22) scale(0.95)"
              d="M0 -24 L5 -10 L19 -14 L11 -2 L24 4 L10 9 L12 20 L2 14 L0 26 L-2 14 L-12 20 L-10 9 L-24 4 L-11 -2 L-19 -14 L-5 -10 Z"
            />
            <path
              transform="translate(46 470) rotate(-28) scale(1.15)"
              d="M0 -24 L5 -10 L19 -14 L11 -2 L24 4 L10 9 L12 20 L2 14 L0 26 L-2 14 L-12 20 L-10 9 L-24 4 L-11 -2 L-19 -14 L-5 -10 Z"
            />
            <path
              transform="translate(212 535) rotate(12) scale(0.75)"
              d="M0 -24 L5 -10 L19 -14 L11 -2 L24 4 L10 9 L12 20 L2 14 L0 26 L-2 14 L-12 20 L-10 9 L-24 4 L-11 -2 L-19 -14 L-5 -10 Z"
            />
          </g>
        </svg>
      )}
      {skin === "rainforest" && (
        <svg viewBox="0 0 260 640" className="h-full w-full" preserveAspectRatio="xMidYMid slice">
          <g stroke="rgba(167,243,208,0.2)" strokeWidth="1.2" strokeLinecap="round">
            <line x1="40" y1="60" x2="26" y2="115" />
            <line x1="190" y1="130" x2="174" y2="195" />
            <line x1="220" y1="360" x2="206" y2="415" />
          </g>
          <path
            d="M0 640 C30 560 95 520 175 510 C130 560 95 605 70 640 Z"
            fill="rgba(110,231,183,0.14)"
          />
          <path
            d="M260 0 C220 55 185 95 160 140 C205 110 238 85 260 55 Z"
            fill="rgba(110,231,183,0.12)"
          />
        </svg>
      )}
      {skin === "starry" && (
        <svg viewBox="0 0 260 640" className="h-full w-full" preserveAspectRatio="xMidYMid slice">
          <g fill="rgba(224,231,255,0.65)">
            <path transform="translate(212 72) scale(0.9)" d="M0 -8 L2 -2 L8 0 L2 2 L0 8 L-2 2 L-8 0 L-2 -2 Z" />
            <path transform="translate(42 462) scale(0.7)" d="M0 -8 L2 -2 L8 0 L2 2 L0 8 L-2 2 L-8 0 L-2 -2 Z" />
            <circle cx="190" cy="145" r="1.5" />
            <circle cx="228" cy="210" r="1.2" />
            <circle cx="52" cy="520" r="1.6" />
            <circle cx="205" cy="495" r="1.3" />
          </g>
          <line
            x1="230"
            y1="95"
            x2="165"
            y2="145"
            stroke="url(#sb-meteor)"
            strokeWidth="1.5"
            strokeLinecap="round"
          />
          <defs>
            <linearGradient id="sb-meteor" x1="1" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="#e0e7ff" stopOpacity="0.7" />
              <stop offset="100%" stopColor="#818cf8" stopOpacity="0" />
            </linearGradient>
          </defs>
        </svg>
      )}
      {skin === "desert" && (
        <svg viewBox="0 0 260 640" className="h-full w-full" preserveAspectRatio="none">
          <path
            d="M0 545 Q75 510 155 540 T260 528 L260 640 L0 640 Z"
            fill="rgba(253,230,138,0.14)"
          />
          <path
            d="M18 468 Q95 452 175 466 T252 454"
            fill="none"
            stroke="rgba(254,243,199,0.22)"
            strokeWidth="1.5"
            strokeLinecap="round"
          />
          <path
            d="M36 492 Q120 478 210 492"
            fill="none"
            stroke="rgba(254,243,199,0.16)"
            strokeWidth="1.2"
            strokeLinecap="round"
          />
        </svg>
      )}
      {skin === "sakura" && (
        <svg viewBox="0 0 260 640" className="h-full w-full" preserveAspectRatio="xMidYMid slice">
          <g fill="rgba(251,207,232,0.3)">
            <path transform="translate(205 88) rotate(32)" d="M0 -10 C6 -6 8 4 0 11 C-8 4 -6 -6 0 -10 Z" />
            <path transform="translate(46 475) rotate(-25) scale(1.2)" d="M0 -10 C6 -6 8 4 0 11 C-8 4 -6 -6 0 -10 Z" />
            <path transform="translate(215 510) rotate(58) scale(0.85)" d="M0 -10 C6 -6 8 4 0 11 C-8 4 -6 -6 0 -10 Z" />
          </g>
        </svg>
      )}
      {skin === "cyberpunk" && (
        <svg viewBox="0 0 260 640" className="h-full w-full" preserveAspectRatio="none">
          <g stroke="rgba(34,211,238,0.2)" strokeWidth="1">
            <line x1="0" y1="530" x2="260" y2="530" />
            <line x1="0" y1="560" x2="260" y2="560" />
            <line x1="0" y1="595" x2="260" y2="595" />
            <line x1="130" y1="490" x2="10" y2="640" />
            <line x1="130" y1="490" x2="90" y2="640" />
            <line x1="130" y1="490" x2="170" y2="640" />
            <line x1="130" y1="490" x2="250" y2="640" />
          </g>
          <line x1="0" y1="110" x2="260" y2="110" stroke="rgba(236,72,153,0.25)" strokeWidth="1" />
        </svg>
      )}
      {skin === "snow_mountain" && (
        <svg viewBox="0 0 260 640" className="h-full w-full" preserveAspectRatio="none">
          <polygon points="0,640 85,515 170,640" fill="rgba(224,242,254,0.16)" />
          <polygon points="105,640 195,500 260,605 260,640" fill="rgba(240,249,255,0.2)" />
          <g fill="rgba(255,255,255,0.55)">
            <circle cx="48" cy="110" r="2" />
            <circle cx="212" cy="150" r="2.2" />
            <circle cx="188" cy="445" r="1.8" />
            <circle cx="62" cy="485" r="2.5" />
          </g>
        </svg>
      )}
      {skin === "racing" && (
        <svg viewBox="0 0 260 640" className="h-full w-full" preserveAspectRatio="none">
          <g strokeLinecap="round">
            <line x1="-10" y1="510" x2="270" y2="445" stroke="rgba(225,29,72,0.42)" strokeWidth="2.5" />
            <line x1="-10" y1="528" x2="270" y2="463" stroke="rgba(255,255,255,0.16)" strokeWidth="1.2" />
            <line x1="-10" y1="548" x2="270" y2="483" stroke="rgba(225,29,72,0.24)" strokeWidth="1.5" />
          </g>
          <text
            x="24"
            y="622"
            fill="rgba(255,255,255,0.16)"
            fontSize="10"
            fontWeight="700"
            letterSpacing="3"
          >
            PERFORMANCE
          </text>
        </svg>
      )}
      {skin === "spacex" && (
        <svg viewBox="0 0 260 640" className="h-full w-full" preserveAspectRatio="xMidYMid slice">
          <ellipse
            cx="130"
            cy="560"
            rx="165"
            ry="62"
            fill="none"
            stroke="rgba(56,189,248,0.24)"
            strokeWidth="1.2"
            strokeDasharray="4 4"
            transform="rotate(-14 130 560)"
          />
          <circle cx="206" cy="486" r="3" fill="#38bdf8" />
          <g fill="rgba(255,255,255,0.55)">
            <circle cx="38" cy="128" r="1.3" />
            <circle cx="215" cy="96" r="1.5" />
            <circle cx="198" cy="410" r="1.2" />
          </g>
        </svg>
      )}
      {skin === "classic" && (
        <svg viewBox="0 0 260 640" className="h-full w-full" preserveAspectRatio="none">
          <circle
            cx="240"
            cy="610"
            r="140"
            fill="none"
            stroke="rgba(255,255,255,0.08)"
            strokeWidth="1"
          />
          <circle
            cx="240"
            cy="610"
            r="96"
            fill="none"
            stroke="rgba(255,255,255,0.06)"
            strokeWidth="1"
          />
        </svg>
      )}
    </div>
  );
});

/* ============================================================================
   各主题专属全屏背景矢量艺术与氛围元素
============================================================================ */

function OceanDecor() {
  return (
    <svg viewBox="0 0 1600 960" className="h-full w-full" preserveAspectRatio="xMidYMid slice">
      <defs>
        <linearGradient id="oc-w1" x1="0" y1="0" x2="1" y2="0">
          <stop offset="0%" stopColor="#0284c7" stopOpacity="0.22" />
          <stop offset="50%" stopColor="#06b6d4" stopOpacity="0.18" />
          <stop offset="100%" stopColor="#38bdf8" stopOpacity="0.24" />
        </linearGradient>
        <linearGradient id="oc-w2" x1="0" y1="0" x2="1" y2="0">
          <stop offset="0%" stopColor="#0ea5e9" stopOpacity="0.16" />
          <stop offset="100%" stopColor="#2dd4bf" stopOpacity="0.2" />
        </linearGradient>
      </defs>
      {/* 海面折射光束 */}
      <polygon points="340,0 520,0 320,960 120,960" fill="rgba(255,255,255,0.14)" />
      <polygon points="940,0 1120,0 880,960 720,960" fill="rgba(255,255,255,0.1)" />
      {/* 多层波浪 */}
      <path
        d="M0 730 C220 675 410 785 650 728 C890 670 1120 770 1360 715 C1465 692 1545 708 1600 720 L1600 960 L0 960 Z"
        fill="url(#oc-w2)"
      />
      <path
        d="M0 795 C240 745 480 845 760 790 C1040 735 1280 835 1600 778 L1600 960 L0 960 Z"
        fill="url(#oc-w1)"
      />
      <path
        d="M0 865 C280 825 560 905 880 855 C1180 810 1400 880 1600 845 L1600 960 L0 960 Z"
        fill="rgba(2,132,199,0.22)"
      />
      {/* 浪花泡沫线 */}
      <path
        d="M0 732 C220 677 410 787 650 730 C890 672 1120 772 1360 717 C1465 694 1545 710 1600 722"
        fill="none"
        stroke="rgba(255,255,255,0.45)"
        strokeWidth="2"
      />
      {/* 气泡点缀 */}
      <g fill="rgba(255,255,255,0.34)" stroke="rgba(255,255,255,0.5)" strokeWidth="1">
        <circle cx="260" cy="640" r="8" />
        <circle cx="290" cy="590" r="4.5" />
        <circle cx="1320" cy="610" r="10" />
        <circle cx="1355" cy="555" r="5" />
        <circle cx="1275" cy="520" r="3.5" />
        <circle cx="780" cy="675" r="6" />
        <circle cx="1440" cy="240" r="7" />
        <circle cx="1470" cy="200" r="3.5" />
      </g>
    </svg>
  );
}

function MapleDecor() {
  const leaves = [
    { x: 180, y: 150, r: -18, s: 1.5, c: "rgba(220,72,50,0.24)" },
    { x: 1410, y: 140, r: 26, s: 1.8, c: "rgba(234,88,12,0.24)" },
    { x: 1220, y: 310, r: -35, s: 1.15, c: "rgba(245,158,11,0.26)" },
    { x: 310, y: 760, r: 14, s: 1.9, c: "rgba(185,50,32,0.22)" },
    { x: 1440, y: 780, r: -24, s: 2.1, c: "rgba(220,72,50,0.22)" },
    { x: 960, y: 840, r: 42, s: 1.25, c: "rgba(234,88,12,0.2)" },
    { x: 640, y: 120, r: 30, s: 0.95, c: "rgba(249,115,22,0.22)" },
    { x: 1495, y: 470, r: -15, s: 1.3, c: "rgba(217,72,50,0.2)" },
  ];
  return (
    <svg viewBox="0 0 1600 960" className="h-full w-full" preserveAspectRatio="xMidYMid slice">
      {/* 秋风飘动弧线 */}
      <path
        d="M-40 280 C340 180 680 390 1080 260 C1300 188 1480 220 1640 160"
        fill="none"
        stroke="rgba(234,88,12,0.14)"
        strokeWidth="2"
      />
      <path
        d="M-40 760 C420 660 840 840 1240 720 C1420 666 1520 690 1640 660"
        fill="none"
        stroke="rgba(245,158,11,0.16)"
        strokeWidth="1.5"
      />
      {leaves.map((leaf, idx) => (
        <path
          key={idx}
          transform={`translate(${leaf.x} ${leaf.y}) rotate(${leaf.r}) scale(${leaf.s})`}
          d="M0 -28 L6 -11 L22 -16 L12 -2 L28 5 L11 10 L14 23 L2 16 L0 30 L-2 16 L-14 23 L-11 10 L-28 5 L-12 -2 L-22 -16 L-6 -11 Z"
          fill={leaf.c}
        />
      ))}
    </svg>
  );
}

function RainforestDecor() {
  return (
    <svg viewBox="0 0 1600 960" className="h-full w-full" preserveAspectRatio="xMidYMid slice">
      {/* 热带阔叶剪影 */}
      <g fill="rgba(5,150,105,0.16)">
        <path d="M0 960 C70 760 220 650 430 630 C320 755 240 865 180 960 Z" />
        <path d="M1600 0 C1440 85 1310 190 1220 340 C1365 275 1495 190 1600 105 Z" />
        <path d="M1600 960 C1460 800 1320 720 1140 700 C1270 800 1380 885 1450 960 Z" />
      </g>
      <g fill="rgba(16,185,129,0.13)">
        <path d="M0 0 C140 70 250 165 320 290 C190 230 90 160 0 85 Z" />
      </g>
      {/* 细雨雨丝 */}
      <g stroke="rgba(16,185,129,0.22)" strokeWidth="1.5" strokeLinecap="round">
        <line x1="260" y1="80" x2="230" y2="185" />
        <line x1="540" y1="40" x2="512" y2="135" />
        <line x1="920" y1="90" x2="890" y2="195" />
        <line x1="1260" y1="120" x2="1230" y2="225" />
        <line x1="1460" y1="360" x2="1432" y2="455" />
        <line x1="420" y1="680" x2="394" y2="770" />
        <line x1="1080" y1="640" x2="1050" y2="740" />
      </g>
      {/* 森林萤火微光 */}
      <g fill="rgba(163,230,53,0.45)">
        <circle cx="340" cy="540" r="4" />
        <circle cx="1290" cy="480" r="4.5" />
        <circle cx="1180" cy="790" r="3.5" />
        <circle cx="620" cy="840" r="3.5" />
      </g>
    </svg>
  );
}

function StarryDecor() {
  const stars = [
    [140, 110, 2.2], [290, 65, 1.5], [460, 140, 1.8], [670, 82, 2.4],
    [890, 130, 1.4], [1080, 74, 2.1], [1290, 145, 2.6], [1470, 96, 1.9],
    [1380, 290, 1.6], [1510, 420, 2.1], [1420, 690, 1.8], [1260, 820, 2.2],
    [980, 870, 1.5], [560, 850, 1.9], [230, 790, 2.3], [110, 520, 1.5],
  ];
  return (
    <svg viewBox="0 0 1600 960" className="h-full w-full" preserveAspectRatio="xMidYMid slice">
      <defs>
        <linearGradient id="st-meteor" x1="1" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="#ffffff" stopOpacity="0.95" />
          <stop offset="40%" stopColor="#a5b4fc" stopOpacity="0.45" />
          <stop offset="100%" stopColor="#6366f1" stopOpacity="0" />
        </linearGradient>
      </defs>
      {/* 星座连线 */}
      <polyline
        points="1080,74 1290,145 1470,96 1380,290"
        fill="none"
        stroke="rgba(199,210,254,0.22)"
        strokeWidth="1"
        strokeDasharray="3 4"
      />
      <polyline
        points="140,110 290,65 460,140"
        fill="none"
        stroke="rgba(199,210,254,0.18)"
        strokeWidth="1"
      />
      {/* 繁星点点 */}
      <g fill="rgba(238,242,255,0.8)">
        {stars.map(([cx, cy, r], idx) => (
          <circle key={idx} cx={cx} cy={cy} r={r} />
        ))}
      </g>
      {/* 四芒星高亮 */}
      <g fill="rgba(255,255,255,0.9)">
        <path transform="translate(1290 145) scale(1.25)" d="M0 -10 L2.2 -2.2 L10 0 L2.2 2.2 L0 10 L-2.2 2.2 L-10 0 L-2.2 -2.2 Z" />
        <path transform="translate(670 82) scale(0.95)" d="M0 -10 L2.2 -2.2 L10 0 L2.2 2.2 L0 10 L-2.2 2.2 L-10 0 L-2.2 -2.2 Z" />
        <path transform="translate(230 790) scale(1.1)" d="M0 -10 L2.2 -2.2 L10 0 L2.2 2.2 L0 10 L-2.2 2.2 L-10 0 L-2.2 -2.2 Z" />
      </g>
      {/* 弯月 */}
      <path
        d="M1455 170 A34 34 0 1 1 1412 132 A26 26 0 1 0 1455 170 Z"
        fill="rgba(224,231,255,0.5)"
      />
      {/* 流星轨迹 */}
      <line x1="1180" y1="45" x2="985" y2="175" stroke="url(#st-meteor)" strokeWidth="2.2" strokeLinecap="round" />
      <line x1="1540" y1="260" x2="1405" y2="355" stroke="url(#st-meteor)" strokeWidth="1.8" strokeLinecap="round" />
    </svg>
  );
}

function DesertDecor() {
  return (
    <svg viewBox="0 0 1600 960" className="h-full w-full" preserveAspectRatio="xMidYMid slice">
      {/* 暖金落日 */}
      <circle cx="1320" cy="210" r="95" fill="rgba(251,191,36,0.22)" />
      <circle cx="1320" cy="210" r="56" fill="rgba(245,158,11,0.24)" />
      {/* 层叠沙丘 */}
      <path
        d="M0 740 Q320 620 680 735 T1360 700 Q1490 680 1600 715 L1600 960 L0 960 Z"
        fill="rgba(217,119,6,0.18)"
      />
      <path
        d="M0 820 Q410 730 840 825 T1600 790 L1600 960 L0 960 Z"
        fill="rgba(180,83,9,0.2)"
      />
      {/* 流动风沙丝带 */}
      <g fill="none" stroke="rgba(217,119,6,0.28)" strokeLinecap="round">
        <path d="M-20 420 Q360 365 740 425 T1520 385" strokeWidth="2" />
        <path d="M120 465 Q480 420 880 472 T1620 435" strokeWidth="1.4" strokeDasharray="18 10" />
        <path d="M60 640 Q460 595 920 650 T1620 610" strokeWidth="1.6" />
      </g>
      {/* 细沙粒 */}
      <g fill="rgba(180,83,9,0.34)">
        <circle cx="380" cy="395" r="2.2" />
        <circle cx="430" cy="412" r="1.6" />
        <circle cx="840" cy="442" r="2.4" />
        <circle cx="1160" cy="402" r="1.8" />
        <circle cx="1390" cy="590" r="2.3" />
        <circle cx="290" cy="620" r="2" />
      </g>
    </svg>
  );
}

function SakuraDecor() {
  const petals = [
    [220, 140, 28, 1.3], [520, 95, -22, 1.0], [940, 120, 44, 1.1],
    [1360, 165, -16, 1.5], [1480, 380, 52, 1.2], [1340, 740, -34, 1.6],
    [880, 845, 18, 1.15], [310, 780, -40, 1.4], [145, 490, 36, 1.0],
  ];
  return (
    <svg viewBox="0 0 1600 960" className="h-full w-full" preserveAspectRatio="xMidYMid slice">
      {/* 柔风弧线 */}
      <path
        d="M-30 220 C360 140 760 310 1220 190 C1420 138 1530 160 1630 135"
        fill="none"
        stroke="rgba(236,72,153,0.16)"
        strokeWidth="1.8"
      />
      {/* 飘落樱花瓣 */}
      <g fill="rgba(236,72,153,0.24)">
        {petals.map(([x, y, rot, s], idx) => (
          <path
            key={idx}
            transform={`translate(${x} ${y}) rotate(${rot}) scale(${s})`}
            d="M0 -13 C7 -9 10 3 0 14 C-10 3 -7 -9 0 -13 M-2 -11 L0 -7 L2 -11"
          />
        ))}
      </g>
    </svg>
  );
}

function CyberpunkDecor() {
  return (
    <svg viewBox="0 0 1600 960" className="h-full w-full" preserveAspectRatio="xMidYMid slice">
      <defs>
        <linearGradient id="cy-sun" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="#f472b6" stopOpacity="0.48" />
          <stop offset="55%" stopColor="#ec4899" stopOpacity="0.28" />
          <stop offset="100%" stopColor="#22d3ee" stopOpacity="0.06" />
        </linearGradient>
        <linearGradient id="cy-grid" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="#ec4899" stopOpacity="0.55" />
          <stop offset="100%" stopColor="#22d3ee" stopOpacity="0.28" />
        </linearGradient>
      </defs>
      {/* 赛博落日圆盘 */}
      <circle cx="1140" cy="470" r="175" fill="url(#cy-sun)" />
      {/* 赛博天际线剪影 */}
      <path
        d="M0 640 L0 480 L70 480 L70 410 L130 410 L130 510 L195 510 L195 360 L265 360 L265 495 L340 495 L340 440 L420 440 L420 530 L520 530 L520 390 L590 390 L590 520 L740 520 L740 455 L830 455 L830 545 L970 545 L970 430 L1035 430 L1035 520 L1185 520 L1185 350 L1255 350 L1255 470 L1340 470 L1340 385 L1430 385 L1430 490 L1515 490 L1515 425 L1600 425 L1600 640 Z"
        fill="rgba(10, 6, 26, 0.72)"
      />
      {/* 霓虹建筑窗格 */}
      <g fill="rgba(34,211,238,0.65)">
        <rect x="215" y="388" width="12" height="4" />
        <rect x="236" y="388" width="12" height="4" />
        <rect x="215" y="408" width="24" height="4" />
        <rect x="1205" y="378" width="14" height="4" />
        <rect x="1226" y="398" width="14" height="4" />
        <rect x="1365" y="415" width="18" height="4" />
      </g>
      <g fill="rgba(236,72,153,0.72)">
        <rect x="540" y="415" width="14" height="4" />
        <rect x="562" y="435" width="12" height="4" />
        <rect x="990" y="458" width="16" height="4" />
        <rect x="1450" y="510" width="14" height="4" />
      </g>
      {/* 地平线霓虹光带 */}
      <line x1="0" y1="640" x2="1600" y2="640" stroke="#22d3ee" strokeOpacity="0.65" strokeWidth="2" />
      {/* 透视赛博网格 */}
      <g stroke="url(#cy-grid)" strokeWidth="1.2">
        <line x1="0" y1="675" x2="1600" y2="675" />
        <line x1="0" y1="720" x2="1600" y2="720" />
        <line x1="0" y1="778" x2="1600" y2="778" />
        <line x1="0" y1="852" x2="1600" y2="852" />
        <line x1="800" y1="640" x2="-220" y2="960" />
        <line x1="800" y1="640" x2="80" y2="960" />
        <line x1="800" y1="640" x2="360" y2="960" />
        <line x1="800" y1="640" x2="620" y2="960" />
        <line x1="800" y1="640" x2="980" y2="960" />
        <line x1="800" y1="640" x2="1240" y2="960" />
        <line x1="800" y1="640" x2="1520" y2="960" />
        <line x1="800" y1="640" x2="1820" y2="960" />
      </g>
    </svg>
  );
}

function SnowMountainDecor() {
  const flakes = [
    [160, 120, 4], [340, 190, 3], [580, 90, 4.5], [860, 150, 3.2],
    [1140, 110, 5], [1390, 180, 3.8], [1510, 310, 4.2], [1260, 390, 3],
    [240, 460, 3.5], [460, 540, 2.8], [1420, 520, 3.6],
  ];
  return (
    <svg viewBox="0 0 1600 960" className="h-full w-full" preserveAspectRatio="xMidYMid slice">
      {/* 远景雪山群峰 */}
      <polygon points="0,960 280,530 560,960" fill="rgba(148,163,184,0.2)" />
      <polygon points="360,960 760,440 1160,960" fill="rgba(100,116,139,0.18)" />
      <polygon points="880,960 1280,470 1600,880 1600,960" fill="rgba(148,163,184,0.22)" />
      {/* 雪峰阳面冰川高光 */}
      <polygon points="760,440 655,610 725,585 765,625 815,575 865,610" fill="rgba(255,255,255,0.68)" />
      <polygon points="1280,470 1190,615 1245,595 1288,630 1338,588 1378,610" fill="rgba(255,255,255,0.62)" />
      <polygon points="280,530 215,638 260,620 292,648 338,620" fill="rgba(255,255,255,0.58)" />
      {/* 飘雪冰晶 */}
      <g fill="rgba(255,255,255,0.78)">
        {flakes.map(([cx, cy, r], idx) => (
          <circle key={idx} cx={cx} cy={cy} r={r} />
        ))}
      </g>
      {/* 六角雪花点缀 */}
      <g stroke="rgba(255,255,255,0.7)" strokeWidth="1.3" strokeLinecap="round">
        {[
          [1140, 110],
          [1430, 260],
          [260, 220],
        ].map(([x, y], idx) => (
          <g key={idx} transform={`translate(${x} ${y})`}>
            <line x1="0" y1="-10" x2="0" y2="10" />
            <line x1="-8.6" y1="-5" x2="8.6" y2="5" />
            <line x1="-8.6" y1="5" x2="8.6" y2="-5" />
          </g>
        ))}
      </g>
    </svg>
  );
}

function RacingDecor() {
  return (
    <svg viewBox="0 0 1600 960" className="h-full w-full" preserveAspectRatio="xMidYMid slice">
      <defs>
        <linearGradient id="m3-body" x1="0" y1="0" x2="1" y2="0.4">
          <stop offset="0%" stopColor="#9f1239" stopOpacity="0.92" />
          <stop offset="48%" stopColor="#e11d48" stopOpacity="0.95" />
          <stop offset="100%" stopColor="#4c0519" stopOpacity="0.95" />
        </linearGradient>
        <linearGradient id="m3-glass" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0%" stopColor="#0f172a" stopOpacity="0.95" />
          <stop offset="100%" stopColor="#334155" stopOpacity="0.85" />
        </linearGradient>
        <linearGradient id="m3-streak" x1="0" y1="0" x2="1" y2="0">
          <stop offset="0%" stopColor="#e11d48" stopOpacity="0" />
          <stop offset="60%" stopColor="#fb7185" stopOpacity="0.65" />
          <stop offset="100%" stopColor="#ffffff" stopOpacity="0.9" />
        </linearGradient>
        <pattern id="carbon-grid" width="16" height="16" patternUnits="userSpaceOnUse">
          <path d="M0 16 L16 0" stroke="rgba(255,255,255,0.035)" strokeWidth="1.5" />
        </pattern>
      </defs>

      {/* 碳纤维斜纹底感 */}
      <rect width="1600" height="960" fill="url(#carbon-grid)" />

      {/* 赛道地面反射与竞速流光 */}
      <ellipse cx="1060" cy="760" rx="460" ry="62" fill="rgba(225,29,72,0.18)" />
      <g strokeLinecap="round">
        <line x1="120" y1="590" x2="1520" y2="520" stroke="url(#m3-streak)" strokeWidth="3" />
        <line x1="40" y1="650" x2="1580" y2="572" stroke="rgba(225,29,72,0.38)" strokeWidth="2" />
        <line x1="220" y1="745" x2="1590" y2="682" stroke="rgba(255,255,255,0.18)" strokeWidth="1.5" />
        <line x1="80" y1="810" x2="1480" y2="758" stroke="rgba(225,29,72,0.28)" strokeWidth="2.5" />
      </g>

      {/* Tesla Model 3 Performance (Highland) 极速剪影艺术 */}
      <g transform="translate(560 475) scale(1.12)">
        {/* 车底投影 */}
        <ellipse cx="385" cy="238" rx="345" ry="22" fill="rgba(0,0,0,0.65)" />
        {/* 碳纤维尾翼 */}
        <path d="M62 118 L112 106 L122 114 L74 125 Z" fill="#18181b" stroke="#fb7185" strokeWidth="1.2" />
        {/* 车身流体主轮廓（烈焰红 Model 3 Performance） */}
        <path
          d="M78 134 C115 112 195 72 308 62 C412 53 498 78 576 118 C646 126 708 140 734 166 C744 178 742 198 730 212 L686 216 C678 172 642 146 600 146 C558 146 522 172 514 216 L246 216 C238 172 202 146 160 146 C118 146 82 172 74 216 L54 206 C46 184 54 150 78 134 Z"
          fill="url(#m3-body)"
          stroke="rgba(255,255,255,0.26)"
          strokeWidth="1.5"
        />
        {/* 车顶全景玻璃与溜背车窗 */}
        <path
          d="M172 116 C225 84 295 72 372 72 C442 72 496 90 544 118 L172 116 Z"
          fill="url(#m3-glass)"
          stroke="rgba(255,255,255,0.22)"
          strokeWidth="1"
        />
        {/* 车身腰线高光 */}
        <path
          d="M95 144 C265 130 475 132 708 156"
          fill="none"
          stroke="rgba(255,255,255,0.42)"
          strokeWidth="2"
        />
        {/* 标志性细长锐利 LED 前大灯 */}
        <path
          d="M640 146 L722 158 L705 166 L635 154 Z"
          fill="#ffffff"
        />
        <ellipse cx="718" cy="162" rx="44" ry="12" fill="rgba(255,255,255,0.34)" />
        {/* 尾灯红光 */}
        <path d="M56 146 L94 140 L90 150 L54 155 Z" fill="#fb7185" />
        {/* 后轮 + Warp 暗黑轮毂 + 红色高性能刹车卡钳 */}
        <g transform="translate(160 202)">
          <circle r="48" fill="#09090b" stroke="#27272a" strokeWidth="4" />
          <circle r="33" fill="#18181b" stroke="#52525b" strokeWidth="1.5" />
          <path d="M-18 -14 A22 22 0 0 1 -6 -22 L-2 -10 L-14 -6 Z" fill="#e11d48" />
          <circle r="7" fill="#e11d48" />
        </g>
        {/* 前轮 + 红色高性能刹车卡钳 */}
        <g transform="translate(600 202)">
          <circle r="48" fill="#09090b" stroke="#27272a" strokeWidth="4" />
          <circle r="33" fill="#18181b" stroke="#52525b" strokeWidth="1.5" />
          <path d="M12 -18 A22 22 0 0 1 22 -4 L10 -2 L6 -12 Z" fill="#e11d48" />
          <circle r="7" fill="#e11d48" />
        </g>
      </g>

      {/* 赛道标识水印 */}
      <text
        x="1190"
        y="868"
        fill="rgba(255,255,255,0.18)"
        fontSize="16"
        fontWeight="700"
        letterSpacing="6"
      >
        MODEL 3 PERFORMANCE
      </text>
    </svg>
  );
}

function SpaceXDecor() {
  const stars = [
    [130, 90, 1.5], [280, 150, 1.2], [440, 75, 2], [620, 180, 1.4],
    [820, 95, 1.8], [980, 160, 1.3], [1160, 82, 2.2], [1390, 120, 1.7],
    [1510, 240, 1.4], [1460, 460, 1.6], [1220, 310, 1.2], [320, 420, 1.3],
  ];
  return (
    <svg viewBox="0 0 1600 960" className="h-full w-full" preserveAspectRatio="xMidYMid slice">
      <defs>
        <radialGradient id="sx-earth" cx="50%" cy="100%" r="75%">
          <stop offset="0%" stopColor="#0ea5e9" stopOpacity="0.45" />
          <stop offset="42%" stopColor="#0369a1" stopOpacity="0.22" />
          <stop offset="100%" stopColor="#020617" stopOpacity="0" />
        </radialGradient>
        <linearGradient id="sx-plume" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="#ffffff" stopOpacity="0.95" />
          <stop offset="35%" stopColor="#fb923c" stopOpacity="0.85" />
          <stop offset="75%" stopColor="#f97316" stopOpacity="0.32" />
          <stop offset="100%" stopColor="#ea580c" stopOpacity="0" />
        </linearGradient>
      </defs>

      {/* 深空繁星 */}
      <g fill="rgba(224,242,254,0.75)">
        {stars.map(([cx, cy, r], idx) => (
          <circle key={idx} cx={cx} cy={cy} r={r} />
        ))}
      </g>

      {/* 地球大气弧线 */}
      <ellipse cx="820" cy="1120" rx="980" ry="340" fill="url(#sx-earth)" />
      <path
        d="M-80 865 Q820 675 1680 865"
        fill="none"
        stroke="rgba(56,189,248,0.65)"
        strokeWidth="3"
      />
      <path
        d="M-80 872 Q820 682 1680 872"
        fill="none"
        stroke="rgba(186,230,253,0.28)"
        strokeWidth="10"
      />

      {/* 星链卫星椭圆轨道 */}
      <ellipse
        cx="840"
        cy="660"
        rx="740"
        ry="250"
        fill="none"
        stroke="rgba(56,189,248,0.28)"
        strokeWidth="1.4"
        strokeDasharray="6 6"
        transform="rotate(-11 840 660)"
      />
      <ellipse
        cx="900"
        cy="690"
        rx="610"
        ry="190"
        fill="none"
        stroke="rgba(148,163,184,0.2)"
        strokeWidth="1"
        transform="rotate(7 900 690)"
      />

      {/* 轨道卫星（带太阳能帆板） */}
      <g transform="translate(520 470) rotate(-18)">
        <rect x="-42" y="-5" width="32" height="10" rx="1.5" fill="rgba(56,189,248,0.55)" stroke="#bae6fd" strokeWidth="1" />
        <rect x="10" y="-5" width="32" height="10" rx="1.5" fill="rgba(56,189,248,0.55)" stroke="#bae6fd" strokeWidth="1" />
        <rect x="-8" y="-8" width="16" height="16" rx="2" fill="#e2e8f0" />
        <circle cx="0" cy="0" r="2.5" fill="#38bdf8" />
      </g>
      <g transform="translate(1030 430) rotate(12) scale(0.8)">
        <rect x="-42" y="-5" width="32" height="10" rx="1.5" fill="rgba(56,189,248,0.48)" stroke="#bae6fd" strokeWidth="1" />
        <rect x="10" y="-5" width="32" height="10" rx="1.5" fill="rgba(56,189,248,0.48)" stroke="#bae6fd" strokeWidth="1" />
        <rect x="-8" y="-8" width="16" height="16" rx="2" fill="#e2e8f0" />
      </g>

      {/* 火箭发射抛物线遥测轨迹 */}
      <path
        d="M1140 830 Q1245 550 1350 265"
        fill="none"
        stroke="rgba(251,146,60,0.42)"
        strokeWidth="1.8"
        strokeDasharray="5 5"
      />

      {/* SpaceX 升空火箭与尾焰 */}
      <g transform="translate(1340 278) rotate(22)">
        {/* 尾焰 */}
        <path d="M-9 58 L0 165 L9 58 Z" fill="url(#sx-plume)" />
        <path d="M-4 58 L0 112 L4 58 Z" fill="rgba(255,255,255,0.9)" />
        {/* 箭体 */}
        <path
          d="M0 -52 C9 -36 11 -16 11 4 L11 54 L-11 54 L-11 4 C-11 -16 -9 -36 0 -52 Z"
          fill="#f8fafc"
          stroke="#94a3b8"
          strokeWidth="1"
        />
        {/* 顶部隔热黑条与着陆栅格翼 */}
        <rect x="-11" y="14" width="22" height="6" fill="#0f172a" />
        <polygon points="-11,36 -22,56 -11,54" fill="#cbd5e1" />
        <polygon points="11,36 22,56 11,54" fill="#cbd5e1" />
        {/* 舷窗 */}
        <circle cx="0" cy="-12" r="3.5" fill="#0ea5e9" />
      </g>
    </svg>
  );
}

function ClassicDecor() {
  return (
    <svg viewBox="0 0 1600 960" className="h-full w-full" preserveAspectRatio="xMidYMid slice">
      <circle cx="1440" cy="140" r="280" fill="none" stroke="rgba(99,102,241,0.1)" strokeWidth="1.5" />
      <circle cx="1440" cy="140" r="190" fill="none" stroke="rgba(99,102,241,0.08)" strokeWidth="1" />
      <circle cx="180" cy="840" r="240" fill="none" stroke="rgba(148,163,184,0.14)" strokeWidth="1.5" />
    </svg>
  );
}
