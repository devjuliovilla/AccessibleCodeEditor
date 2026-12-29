type Props = { // Contrae aquí: 3 líneas
  titulo: string;
  lineas: string[];
};

export function Lista({ titulo, lineas }: Props) { // Contrae aquí: 14 líneas
  return (
    <section> {/* Contrae aquí: 10 líneas */}
      <h2>{titulo}</h2>
      <ul> {/* Contrae aquí: 3 líneas */}
        {lineas.map((l) => <li key={l}>{l}</li>)}
        <li>Contrae desde aquí la lista</li>
      </ul>
      <input
        type="text"
        aria-label="Nombre"
      />
    </section>
  );
}
