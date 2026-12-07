/** PatchBay app mark — a mic on a gradient tile. Matches build/logo.svg, which
    is the source for the window/taskbar icon, so the in-app brand and the OS
    icon stay identical. Scales cleanly from sidebar size up. */
export default function Logo({ size = 28 }: { size?: number }): JSX.Element {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 512 512"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      aria-hidden
    >
      <defs>
        <linearGradient id="pb-tile" x1="64" y1="48" x2="448" y2="464" gradientUnits="userSpaceOnUse">
          <stop stopColor="#6f9bff" />
          <stop offset="0.55" stopColor="#5b8def" />
          <stop offset="1" stopColor="#7c6ff0" />
        </linearGradient>
      </defs>
      <rect x="48" y="48" width="416" height="416" rx="104" fill="url(#pb-tile)" />
      <rect x="206" y="120" width="100" height="180" rx="50" fill="#fff" />
      <g stroke="#5b8def" strokeWidth="9" strokeLinecap="round" opacity="0.55">
        <line x1="224" y1="162" x2="288" y2="162" />
        <line x1="224" y1="192" x2="288" y2="192" />
        <line x1="224" y1="222" x2="288" y2="222" />
      </g>
      <g stroke="#fff" strokeWidth="22" strokeLinecap="round" fill="none">
        <path d="M168 268 a88 88 0 0 0 176 0" />
        <line x1="256" y1="356" x2="256" y2="392" />
        <line x1="212" y1="402" x2="300" y2="402" />
      </g>
    </svg>
  )
}
