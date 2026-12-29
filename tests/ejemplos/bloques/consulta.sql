CREATE TABLE Clientes ( -- Contrae aquí: 4 líneas
    Id INT PRIMARY KEY,
    Nombre NVARCHAR(50),
    Activo BIT
);
GO

CREATE PROCEDURE ListarClientes
AS
BEGIN -- Contrae aquí: 13 líneas
    BEGIN TRY -- Contrae aquí: 7 líneas
        SELECT Id,
            CASE -- Contrae aquí: 3 líneas
                WHEN Activo = 1 THEN 'END'
                ELSE 'No'
            END
        FROM Clientes;
    END TRY
    BEGIN CATCH -- Contrae aquí: 2 líneas
        THROW;
    END CATCH
    SELECT 1;
END
GO
