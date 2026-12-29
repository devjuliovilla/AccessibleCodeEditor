using Tienda.Datos;
using Tienda.Dominio;

namespace Tienda.Servicios;

public interface IServicioDePedidos
{
    Task<Pedido?> PagarAsync(int id);
    void Guardar(Pedido pedido);
}

public class ServicioDePedidos(IRepositorio<Pedido> pedidos, IAvisador avisador) : IServicioDePedidos
{
    private readonly Impresora _impresora = new() { Nombre = "taller" };

    public async Task<Pedido?> PagarAsync(int id)
    {
        var pedido = await pedidos.BuscarAsync(id);
        if (pedido is not { Estado: Estado.Nuevo })
        {
            return null;
        }
        pedido.Estado = Estado.Pagado;
        Guardar(pedido);
        await avisador.EnviarAsync(pedido.Cliente, pedido.Nombre);
        _impresora.Enviar(pedido.Cliente.Direccion.Ciudad.Nombre, 2);
        foreach (var linea in pedido.Lineas)
        {
            _impresora.Enviar(linea.Producto.Nombre);
        }
        return pedido;
    }

    public void Guardar(Pedido pedido) => pedidos.Guardar(pedido);
}

public class ServicioDeClientes
{
    private readonly IRepositorioDeClientes _clientes;
    private readonly IAvisador _avisador;

    public ServicioDeClientes(IRepositorioDeClientes clientes, IAvisador avisador)
    {
        _clientes = clientes;
        _avisador = avisador;
    }

    public void Saludar(int id)
    {
        var cliente = _clientes.Buscar(id);
        if (cliente?.Direccion.Ciudad.Nombre is { } ciudad)
        {
            _avisador.Enviar(cliente, "Hola, " + ciudad.Trim());
        }
        _clientes.Guardar(new Cliente { Nombre = "Nuevo", Direccion = { Calle = "Mayor" } });
    }

    public string[] Ciudades() =>
        _clientes.Activos().Select(c => c.Direccion).Select(d => d.Ciudad.Nombre).ToArray();

    public Cliente? Mejor()
    {
        var grupos = from c in _clientes.Todos()
                     where c.Activo
                     orderby c.Gastado()
                     select c;
        return grupos.MaxBy(c => c.Pedidos.Count);
    }
}
