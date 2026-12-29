using Tienda.Dominio;

namespace Tienda.Servicios;

public interface IAvisador
{
    void Enviar(Cliente cliente, string texto);
    Task EnviarAsync(Cliente cliente, string texto);
}

public class AvisadorPorCorreo : IAvisador
{
    public string Nombre => "correo";

    public void Enviar(Cliente cliente, string texto) =>
        Console.WriteLine($"{Nombre} a {cliente.Nombre}: {texto}");

    public Task EnviarAsync(Cliente cliente, string texto)
    {
        Enviar(cliente, texto);
        return Task.CompletedTask;
    }
}

public class AvisadorPorMensaje : IAvisador
{
    public string Nombre => "mensaje";

    public void Enviar(Cliente cliente, string texto) =>
        Console.WriteLine($"{Nombre} a {cliente.Direccion.Ciudad.Nombre}: {texto}");

    public Task EnviarAsync(Cliente cliente, string texto) =>
        Task.Run(() => Enviar(cliente, texto));
}

/// No es un avisador, pero sus métodos se llaman igual.
public class Impresora
{
    public string Nombre { get; set; } = "";
    public void Enviar(string texto) { }
    public void Enviar(string texto, int copias) { }
    public void Guardar(string ruta) { }
}
