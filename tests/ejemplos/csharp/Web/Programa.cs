using Tienda.Datos;
using Tienda.Dominio;
using Tienda.Servicios;
using Avisos = Tienda.Servicios.IAvisador;

namespace Tienda.Web;

/// Un contenedor mínimo, para no depender de paquetes.
public class Servicios
{
    private readonly Dictionary<Type, object> _datos = [];
    public Servicios Agregar<TServicio, TClase>(TClase clase) where TClase : TServicio
    {
        _datos[typeof(TServicio)] = clase!;
        return this;
    }
    public T Obtener<T>() => (T)_datos[typeof(T)];
}

public static class Extensiones
{
    public static Servicios AgregarTienda(this Servicios servicios) =>
        servicios
            .Agregar<IAvisador, AvisadorPorCorreo>(new AvisadorPorCorreo())
            .Agregar<IRepositorioDeClientes, RepositorioDeClientes>(new RepositorioDeClientes());

    public static string Corto(this IEntidad entidad) => entidad.Nombre[..1];
}

public static class Programa
{
    public static void Main()
    {
        var servicios = new Servicios().AgregarTienda();
        var avisador = servicios.Obtener<Avisos>();
        var clientes = servicios.Obtener<IRepositorioDeClientes>();
        clientes.Guardar(new Cliente { Id = 1, Nombre = "Ana" });
        if (clientes.Buscar(1) is Cliente ana && ana.Activo)
        {
            avisador.Enviar(ana, ana.Corto());
            avisador.Enviar(texto: ana.Describir(), cliente: ana);
        }
        var copia = new Linea(new Producto { Nombre = "Pan" }, 1) with { Cantidad = 3 };
        Console.WriteLine(copia.Producto.Nombre);
        try
        {
            clientes.Todos().First().Pedidos[0].Cliente.Direccion.Calle.ToUpper();
        }
        catch (InvalidOperationException error)
        {
            Console.WriteLine(error.Message);
        }
    }
}
